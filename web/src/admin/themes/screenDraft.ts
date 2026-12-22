import type { Theme } from '../../lib/theme';
import type { Site } from '../../lib/types';

export const SCREEN_PREVIEW = { ready: 'sn-theme-ready', draft: 'sn-theme-draft' } as const;

export type ScreenDraft = { type: typeof SCREEN_PREVIEW.draft; screen: 'open' | 'pay'; site: Site; theme: Theme };
