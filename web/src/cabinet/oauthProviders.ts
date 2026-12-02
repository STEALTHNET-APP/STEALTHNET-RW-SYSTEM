export type OauthProvider = 'google' | 'apple' | 'yandex';

export const OAUTH_PROVIDERS: readonly OauthProvider[] = ['google', 'apple', 'yandex'];

export function providerOf(value: string | null | undefined): OauthProvider | null {
  return OAUTH_PROVIDERS.find((provider) => provider === value) ?? null;
}

export function shownProviders(oauth: Partial<Record<OauthProvider, boolean>> | undefined): OauthProvider[] {
  return OAUTH_PROVIDERS.filter((provider) => oauth?.[provider] === true);
}
