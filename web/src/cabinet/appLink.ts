export const HAPP_ADD = 'happ://add/{url}';

export function fillLink(link: string, url: string, brand: string, happ?: string | null): string {
  if (happ && link.trim() === HAPP_ADD) {
    return happ;
  }
  return link.split('{url}').join(url).split('{name}').join(encodeURIComponent(brand));
}

export function stepLink(link: string, url: string | null, brand: string, happ?: string | null): string | null {
  return url || !link.includes('{url}') ? fillLink(link, url ?? '', brand, happ) : null;
}

export function isWebLink(link: string): boolean {
  return /^https:\/\//i.test(link);
}
