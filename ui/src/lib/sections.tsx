// A page that is one section on screen at a time: `/base/:section`, with FinUI's <SectionNav> beside it. Settings and
// Server are built on it. This decides which section is open; a bare `/base`, an unknown section and the anchors of the
// time when they were one long page are forwarded to the section that has what they mean.

import { useLayoutEffect } from 'react';
import { navigate } from './router';

/** The section the address names, or null while it is being forwarded to another address. `visible` are the sections this
 *  person may see, in order; `legacy` says which section holds what an old anchor (`/base#jobs`) pointed at. */
export function useSection<S extends { key: string }>(
  base: string,
  params: { section?: string },
  visible: S[],
  legacy: Record<string, string> = {},
): S | null {
  const section = visible.find((s) => s.key === params.section) ?? null;

  useLayoutEffect(() => {
    if (section) return;
    const anchor = location.hash.slice(1);
    const known = visible.find((s) => s.key === legacy[anchor]);
    const to = (known ?? visible[0]!).key;
    navigate(`${base}/${to}${known && anchor !== to ? '#' + anchor : ''}`, { replace: true, scroll: false });
  }, [section === null]);

  return section;
}
