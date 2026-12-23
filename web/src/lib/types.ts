import type { Highlight } from '../highlights/model';

export type AdminDesign = 'side' | 'top';
export type AdminTheme = 'dark' | 'light' | 'system';
export type ClientDesign = 'accent' | 'mono' | 'amber';
export type ClientTheme = 'dark' | 'light' | 'client';

export type SubscriptionNames = 'tariff' | 'bot' | 'number';

export type Appearance = {
  admin: AdminDesign;
  admin_theme: AdminTheme;
  client: ClientDesign;
  client_theme: ClientTheme;
  subscription_names?: SubscriptionNames;
  show_kopecks?: boolean;
};

export type Currency = 'USD' | 'RUB';

export type SiteDocument = { title: string; title_en?: string | null; url: string; page?: boolean };

export type Site = {
  brand_name: string;
  title?: string;
  logo_url?: string | null;
  currency: Currency;
  support_url: string | null;
  support_tickets?: boolean;
  support_ai?: { cabinet: boolean; miniapp: boolean };
  support_files?: { max_bytes: number; max_files: number } | null;
  faq?: boolean;
  highlights?: Highlight[] | null;
  bot_username: string | null;
  appearance: Appearance;
  connect?: { mode: 'ours' | 'remnawave'; page_config: string | null };
  autorenew_days_before?: number;
  trial?: { enabled: boolean; days: number; after?: 'connect'; each?: boolean };
  documents?: SiteDocument[];
  payment_consents?: { version: string; required: boolean; text: string; text_en: string; documents: SiteDocument[] }[];
  email_auth?: 'password' | 'code' | null;
  email_reset?: boolean;
  email_confirm?: boolean;
  signup_consent?: string | null;
  captcha?: { provider: 'turnstile' | 'yandex'; site_key: string } | null;
  captcha_spare?: { provider: 'turnstile' | 'yandex'; site_key: string } | null;
  oauth?: { google: boolean; apple: boolean; yandex: boolean };
  clerk?: { publishable_key: string; frontend_api: string } | null;
  access_codes?: boolean;
  client_access?: { miniapp: boolean; miniapp_fullscreen?: boolean; site_login: boolean; devices: boolean; reissue: boolean; delete?: boolean; locations?: boolean; site_link?: boolean; guest_buy?: boolean };
  languages?: { list: Array<'ru' | 'en'>; default: 'ru' | 'en' };
  miniapp?: unknown;
  cabinet?: { css?: string | null } | null;
  maintenance?: Maintenance | null;
  channel?: { name: string; url: string; bonus?: { minor: number; currency: Currency } | null } | null;
};

export type Maintenance = { message: { ru: string; en: string }; until: string | null };

export type Permission =
  | 'clients_read'
  | 'clients_finance'
  | 'clients_disconnect'
  | 'withdrawals'
  | 'clients_write'
  | 'money'
  | 'refunds'
  | 'tariffs'
  | 'infrastructure'
  | 'support'
  | 'marketing'
  | 'modules'
  | 'settings'
  | 'admins'
  | 'clients_login'
  | 'remna_sync'
  | 'backups'
  | 'audit_log'
  | 'bot_management'
  | 'broadcast'
  | 'promo'
  | 'promolinks'
  | 'gifts'
  | 'contests'
  | 'roulette'
  | 'utm'
  | 'clients_export'
  | 'clients_delete'
  | 'discounts'
  | 'balance';

export type AdminRole = 'owner' | 'admin' | 'support' | 'read_only' | 'custom';

export type ModuleMenuItem = {
  module: string;
  label: string;
  icon: string;
  order: number;
};

export type ExtMenuPage = { id: string; title: string };

export type ModuleAccess = 'view' | 'full';

export type ModulePages = Record<string, ModuleAccess>;

export type Me = {
  admin: { admin_id: number; role: AdminRole; permissions: Permission[]; session_id: number; utm_links?: number[] | null; utm_sources?: string[] | null; utm_sums?: boolean; module_pages?: ModulePages };
  email: string | null;
  must_change_password?: boolean;
  permissions: Permission[];
  menu: ModuleMenuItem[];
  pages?: ExtMenuPage[];
  modules?: string[];
  currency: Currency;
  brand_name: string;
  logo_url?: string | null;
  appearance: Appearance;
  remnawave?: boolean;
  maintenance?: boolean;
  site_open?: boolean;
};
