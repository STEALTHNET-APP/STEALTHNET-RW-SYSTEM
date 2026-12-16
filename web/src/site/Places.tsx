import { lazy, Suspense } from 'react';

const FlaggedText = lazy(() => import('./FlaggedText'));

export function Places({ text, countries, flags }: { text: string; countries: string[]; flags: boolean | undefined }) {
  return flags === true && countries.length ? (
    <Suspense fallback={text}>
      <FlaggedText text={text} countries={countries} />
    </Suspense>
  ) : (
    text
  );
}
