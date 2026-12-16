import { countriesIn, countryName } from '../lib/geo';

export type CountryPart = { text: string; code: string | null };

export function countryParts(text: string, countries: string[]): CountryPart[] {
  const out: CountryPart[] = [];
  let at = 0;
  for (const code of countries) {
    const found = [countriesIn([code]), countryName(code)]
      .filter((name): name is string => !!name)
      .map((name) => ({ name, from: text.indexOf(name, at) }))
      .find((place) => place.from >= 0);
    if (!found) {
      continue;
    }
    if (found.from > at) {
      out.push({ text: text.slice(at, found.from), code: null });
    }
    out.push({ text: found.name, code });
    at = found.from + found.name.length;
  }
  if (at < text.length) {
    out.push({ text: text.slice(at), code: null });
  }
  return out;
}
