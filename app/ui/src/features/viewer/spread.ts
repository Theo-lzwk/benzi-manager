export type Screen = { first: number; last: number };

export function screenAt(
  page: number,
  count: number,
  double: boolean,
  coverAlone: boolean,
  landscapes: ReadonlySet<number>,
): Screen {
  const pairedFrom = coverAlone ? 1 : 0;
  if (!double || page < pairedFrom || landscapes.has(page))
    return { first: page, last: page };

  let start = pairedFrom;
  for (const landscape of landscapes) {
    if (landscape < page) start = Math.max(start, landscape + 1);
  }
  const first = page - ((page - start) % 2);
  const last = Math.min(first + 1, count - 1);
  return { first, last: landscapes.has(last) ? first : last };
}

export function pageLabel({ first, last }: Screen, count: number) {
  const range = first === last ? `${first + 1}` : `${first + 1}–${last + 1}`;
  return `${range} / ${count}`;
}

export function pagesIn({ first, last }: Screen) {
  return first === last ? [first] : [first, last];
}
