import { Flag } from '../lib/Flag';
import { countryParts } from './countryParts';

export default function FlaggedText({ text, countries }: { text: string; countries: string[] }) {
  return countryParts(text, countries).map((part, index) =>
    part.code ? (
      <span key={index} className="country">
        <Flag code={part.code} />
        {part.text}
      </span>
    ) : (
      part.text
    ),
  );
}
