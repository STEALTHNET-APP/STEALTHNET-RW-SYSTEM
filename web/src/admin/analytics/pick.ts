export function step(key: string, from: number, count: number, opening: boolean): number | null {
  if (count <= 0) {
    return null;
  }
  const last = count - 1;
  switch (key) {
    case 'ArrowDown':
      return opening ? from : Math.min(last, from + 1);
    case 'ArrowUp':
      return opening ? from : Math.max(0, from - 1);
    case 'Home':
    case 'PageUp':
      return 0;
    case 'End':
    case 'PageDown':
      return last;
    case 'Enter':
    case ' ':
      return opening ? from : null;
    default:
      return null;
  }
}

export function nextByLetter(labels: string[], from: number, letter: string): number | null {
  const want = letter.toLocaleLowerCase('ru');
  for (let k = 1; k <= labels.length; k += 1) {
    const i = (from + k) % labels.length;
    if ((labels[i] ?? '').trim().toLocaleLowerCase('ru').startsWith(want)) {
      return i;
    }
  }
  return null;
}
