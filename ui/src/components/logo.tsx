/** The FinStats logo as a page wears it: the bare mark, one file per theme (app.css shows the one that fits). Where the
 *  logo stands alone (the README, the favicon) it keeps its tile: /assets/logo.svg. */
export function Logo({ size = 24 }: { size?: number }) {
  const mark = { width: size, height: size, alt: '', decoding: 'async' } as const;
  return (
    <span className="brand-logo">
      <img {...mark} className="brand-logo-light" src="/assets/mark-light.svg" />
      <img {...mark} className="brand-logo-dark" src="/assets/mark-dark.svg" />
    </span>
  );
}
