import { Fragment } from 'react';
import { Flag } from './Flag';
import { countryName, namedCountries } from './geo';

export function Countries({ codes }: { codes: string[] }) {
  return namedCountries(codes).map((code, index) => (
    <Fragment key={code}>
      {index ? ', ' : null}
      <span className="country">
        <Flag code={code} />
        {countryName(code)}
      </span>
    </Fragment>
  ));
}
