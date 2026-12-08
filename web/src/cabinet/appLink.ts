export const HAPP_ADD = 'happ://add/{url}';

export function fillLink(link: string, url: string, brand: string, happ?: string | null): string {
  if (happ && link.trim() === HAPP_ADD) {
    return happ;
  }
  return link.split('{url}').join(url).split('{name}').join(encodeURIComponent(brand));
}

export function isWebLink(link: string): boolean {
  return /^https:\/\//i.test(link);
}
