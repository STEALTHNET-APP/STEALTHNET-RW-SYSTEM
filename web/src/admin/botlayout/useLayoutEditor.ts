import { useCallback, useEffect, useMemo, useState } from 'react';
import { api, ApiError } from '../../lib/api';
import {
  blankLink,
  connectState,
  filledView,
  linkChanges,
  linkProblem,
  moduleChanges,
  newLinkKey,
  removeKey,
  sameConnect,
  sameLinks,
  sameRows,
  type Audience,
  type ConnectState,
  type Draft,
  type LayoutView,
  type LinkButton,
  type MenuMode,
  type ModuleLabels,
  type Rows,
  type ScreenKey,
  type ScreenView,
} from './model';

type Drafts = Record<ScreenKey, Draft>;
type Status = { text: string; bad: boolean } | null;

function draftsOf(view: LayoutView): Drafts {
  const out = {} as Drafts;
  for (const screen of view.screens) {
    out[screen.key] = { rows: screen.rows, custom: screen.custom };
  }
  return out;
}

function changedScreen(screen: ScreenView, draft: Draft | undefined): boolean {
  return draft !== undefined && (draft.custom !== screen.custom || !sameRows(draft.rows, screen.rows));
}

function linksOf(view: LayoutView): LinkButton[] {
  return view.screens.flatMap((screen) => screen.links);
}

export function useLayoutEditor() {
  const [view, setView] = useState<LayoutView | null>(null);
  const [moduleLabels, setModuleLabels] = useState<ModuleLabels>({});
  const [drafts, setDrafts] = useState<Drafts | null>(null);
  const [hidden, setHidden] = useState<Record<string, boolean>>({});
  const [shows, setShows] = useState<Record<string, Audience>>({});
  const [mode, setMode] = useState<MenuMode | null>(null);
  const [links, setLinks] = useState<LinkButton[]>([]);
  const [wanted, setWanted] = useState<ConnectState | null>(null);
  const [ask, setAsk] = useState<boolean | null>(null);
  const [commandsOn, setCommandsOn] = useState<boolean | null>(null);
  const [chooseTrial, setChooseTrial] = useState<boolean | null>(null);
  const [always, setAlways] = useState<boolean | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState<Status>(null);

  const apply = useCallback((raw: LayoutView) => {
    const data = filledView(raw);
    setView(data);
    setModuleLabels(data.module_labels ?? {});
    setDrafts(draftsOf(data));
    setHidden({});
    setShows({});
    setMode(null);
    setLinks(linksOf(data));
    setWanted(null);
    setAsk(null);
    setCommandsOn(null);
    setAlways(null);
    setChooseTrial(null);
  }, []);

  useEffect(() => {
    let alive = true;
    api<LayoutView>('/api/admin/bot/layout')
      .then((data) => {
        if (alive) {
          apply(data);
          setError(null);
        }
      })
      .catch((err: unknown) => {
        if (alive) {
          setError(err instanceof ApiError ? err.message : 'Порядок кнопок не загрузился');
        }
      });
    return () => {
      alive = false;
    };
  }, [apply]);

  const hiddenChanges = useMemo(() => {
    if (!view) {
      return {} as Record<string, boolean>;
    }
    const out: Record<string, boolean> = {};
    for (const screen of view.screens) {
      for (const slot of screen.slots) {
        const want = hidden[slot.key];
        if (want !== undefined && want !== slot.hidden) {
          out[slot.key] = want;
        }
      }
    }
    return out;
  }, [view, hidden]);

  const showChanges = useMemo(() => {
    if (!view) {
      return {} as Record<string, Audience>;
    }
    const out: Record<string, Audience> = {};
    for (const screen of view.screens) {
      for (const slot of screen.slots) {
        const want = shows[slot.key];
        if (want !== undefined && want !== slot.show) {
          out[slot.key] = want;
        }
      }
    }
    return out;
  }, [view, shows]);

  const changedScreens = useMemo(
    () => (view && drafts ? view.screens.filter((screen) => changedScreen(screen, drafts[screen.key])) : []),
    [view, drafts],
  );

  const menuMode: MenuMode = mode ?? view?.menu_mode ?? 'classic';
  const modeChanged = view !== null && menuMode !== view.menu_mode;

  const savedLinks = useMemo(() => (view ? linksOf(view) : []), [view]);
  const linksChanged = !sameLinks(links, savedLinks);

  const connect: ConnectState = wanted ?? (view ? connectState(view.connect) : { on: false, menu: false, other: false, picks: null });
  const connectChanged = view !== null && !sameConnect(connect, connectState(view.connect));

  const buyAsk = ask ?? view?.buy.ask ?? false;
  const askChanged = view !== null && buyAsk !== view.buy.ask;

  const commands = commandsOn ?? view?.commands.on ?? false;
  const commandsChanged = view !== null && commands !== view.commands.on;

  const withdrawAlways = always ?? view?.referral.withdraw_always ?? false;
  const alwaysChanged = view !== null && withdrawAlways !== view.referral.withdraw_always;

  const trialAlwaysChoose = chooseTrial ?? view?.trial_always_choose ?? false;
  const trialChanged = view !== null && trialAlwaysChoose !== (view.trial_always_choose ?? false);

  const moduleEdits = useMemo(() => moduleChanges(view?.module_labels, moduleLabels), [view, moduleLabels]);
  const moduleCount = Object.keys(moduleEdits).length;
  const unsaved =
    moduleCount +
    changedScreens.length +
    new Set([...Object.keys(hiddenChanges), ...Object.keys(showChanges)]).size +
    (modeChanged ? 1 : 0) +
    (connectChanged ? 1 : 0) +
    (askChanged ? 1 : 0) +
    (commandsChanged ? 1 : 0) +
    (alwaysChanged ? 1 : 0) +
    (trialChanged ? 1 : 0) +
    linkChanges(savedLinks, links);

  const setRows = useCallback((key: ScreenKey, rows: Rows) => {
    setDrafts((current) => (current ? { ...current, [key]: { rows, custom: true } } : current));
    setStatus(null);
  }, []);

  const resetScreen = useCallback(
    (key: ScreenKey) => {
      const screen = view?.screens.find((s) => s.key === key);
      if (!screen) {
        return;
      }
      setDrafts((current) => (current ? { ...current, [key]: { rows: screen.standard, custom: false } } : current));
      setStatus(null);
    },
    [view],
  );

  const toggleHidden = useCallback(
    (key: string, value: boolean) => {
      setHidden((current) => ({ ...current, [key]: value }));
      setStatus(null);
    },
    [],
  );

  const setShow = useCallback((key: string, value: Audience) => {
    setShows((current) => ({ ...current, [key]: value }));
    setStatus(null);
  }, []);

  const showOf = useCallback((key: string, fallback: Audience) => shows[key] ?? fallback, [shows]);

  const setMenuMode = useCallback((next: MenuMode) => {
    setMode(next);
    setStatus(null);
  }, []);

  const setConnect = useCallback((next: ConnectState) => {
    setWanted(next);
    setStatus(null);
  }, []);

  const setBuyAsk = useCallback((next: boolean) => {
    setAsk(next);
    setStatus(null);
  }, []);

  const setCommands = useCallback((next: boolean) => {
    setCommandsOn(next);
    setStatus(null);
  }, []);

  const setWithdrawAlways = useCallback((next: boolean) => {
    setAlways(next);
    setStatus(null);
  }, []);

  const isHidden = useCallback(
    (key: string, fallback: boolean) => hidden[key] ?? fallback,
    [hidden],
  );

  const addLink = useCallback(
    (screen: ScreenKey, ownScreen = false): string | null => {
      const draft = drafts?.[screen];
      if (!draft) {
        return null;
      }
      const key = newLinkKey(links.map((link) => link.key));
      setLinks((current) => [...current, { ...blankLink(key, screen), ...(ownScreen ? { open_screen: '' } : {}) }]);
      setDrafts((current) => (current ? { ...current, [screen]: { rows: [...current[screen].rows, [key]], custom: true } } : current));
      setStatus(null);
      return key;
    },
    [drafts, links],
  );

  const changeLink = useCallback((key: string, patch: Partial<Pick<LinkButton, 'text' | 'text_en' | 'url' | 'open_screen' | 'style' | 'hidden' | 'show'>>) => {
    setLinks((current) => current.map((link) => (link.key === key ? { ...link, ...patch } : link)));
    setStatus(null);
  }, []);

  const removeLink = useCallback((key: string) => {
    setLinks((current) => current.filter((link) => link.key !== key));
    setDrafts((current) => {
      if (!current) {
        return current;
      }
      const out = { ...current };
      for (const screen of Object.keys(out) as ScreenKey[]) {
        const draft = out[screen];
        if (draft.rows.some((row) => row.includes(key))) {
          out[screen] = { rows: removeKey(draft.rows, key), custom: true };
        }
      }
      return out;
    });
    setStatus(null);
  }, []);

  const cancel = useCallback(() => {
    if (view) {
      apply(view);
      setStatus(null);
    }
  }, [view, apply]);

  const save = useCallback(async () => {
    if (!view || !drafts || unsaved === 0 || busy) {
      return;
    }
    const broken = links.find((link) => linkProblem(link, view.link_text_max) !== null);
    if (broken) {
      const name = broken.text.trim() ? `«${broken.text.trim()}»` : 'без надписи';
      setStatus({ text: `Своя кнопка ${name}: ${linkProblem(broken, view.link_text_max)?.toLowerCase()}`, bad: true });
      return;
    }
    const layouts: Record<string, Rows | null> = {};
    for (const screen of changedScreens) {
      const draft = drafts[screen.key];
      layouts[screen.key] = draft.custom ? draft.rows : null;
    }
    setBusy(true);
    setStatus(null);
    try {
      const body = {
        layouts,
        hidden: hiddenChanges,
        ...(Object.keys(showChanges).length > 0 ? { show: showChanges } : {}),
        ...(modeChanged ? { menu_mode: menuMode } : {}),
        ...(moduleCount ? { module_labels: moduleEdits } : {}),
        ...(linksChanged ? { links } : {}),
        ...(connectChanged ? { connect: { on: connect.on, menu: connect.menu, other_device: connect.other, apps: connect.picks } } : {}),
        ...(askChanged ? { buy_ask: buyAsk } : {}),
        ...(commandsChanged ? { commands } : {}),
        ...(trialChanged ? { trial_always_choose: trialAlwaysChoose } : {}),
        ...(alwaysChanged ? { withdraw_always: withdrawAlways } : {}),
      };
      const saved = await api<LayoutView>('/api/admin/bot/layout', { method: 'PUT', body });
      apply(saved);
      setStatus({ text: 'Сохранено: бот уже показывает кнопки по-новому', bad: false });
    } catch (err) {
      setStatus({ text: err instanceof ApiError ? err.message : 'Порядок кнопок не сохранился', bad: true });
    } finally {
      setBusy(false);
    }
  }, [view, drafts, unsaved, busy, changedScreens, hiddenChanges, showChanges, modeChanged, menuMode, links, linksChanged, connect.on, connect.menu, connect.other, connect.picks, connectChanged, buyAsk, askChanged, commands, commandsChanged, withdrawAlways, alwaysChanged, trialChanged, trialAlwaysChoose, moduleCount, moduleEdits, apply]);

  return {
    moduleLabels,
    moduleCount,
    setModuleLabel: (id: string, lang: 'ru' | 'en', value: string) => {
      setModuleLabels((current) => ({ ...current, [id]: { ...(current[id] ?? { ru: '', en: '' }), [lang]: value } }));
      setStatus(null);
    },
    view,
    drafts,
    error,
    busy,
    status,
    unsaved,
    menuMode,
    modeChanged,
    links,
    linksChanged,
    connect,
    connectChanged,
    setConnect,
    buyAsk,
    setBuyAsk,
    commands,
    setCommands,
    withdrawAlways,
    alwaysChanged,
    setWithdrawAlways,
    trialAlwaysChoose,
    trialChanged,
    setTrialAlwaysChoose: (on: boolean) => {
      setChooseTrial(on);
      setStatus(null);
    },
    setMenuMode,
    setRows,
    resetScreen,
    toggleHidden,
    isHidden,
    hidden,
    setShow,
    showOf,
    shows,
    addLink,
    changeLink,
    removeLink,
    cancel,
    save,
  };
}
