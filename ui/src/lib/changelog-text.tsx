// How a patch note's words are drawn, for both layouts' Patch notes: its emphasis and code as elements, and its dates
// as the browser writes them.

import { Fragment, type ReactNode } from 'react';
import { lang, t } from './i18n';

// Bold before italic, so ** is never read as two empty emphases; an italic opens on a letter, so a lone asterisk in
// running text stays an asterisk.
const MARKED = /\*\*(?<bold>[^*]+)\*\*|\*(?<italic>[^*\s][^*]*?)\*|`(?<code>[^`]+)`/g;

/** A note, which may use **bold**, *italic* and `code`. */
export function NoteText({ children }: { children: string }) {
  const parts: ReactNode[] = [];
  let at = 0;
  for (const m of children.matchAll(MARKED)) {
    parts.push(children.slice(at, m.index), <Marked key={m.index} {...m.groups} />);
    at = m.index + m[0].length;
  }
  parts.push(children.slice(at));
  return <Fragment>{parts}</Fragment>;
}

/** Emphasis may hold code (**a broken `%`-escape**), so what it holds is drawn the same way. */
function Marked({ bold, italic, code }: { bold?: string; italic?: string; code?: string }) {
  if (bold) return <strong><NoteText>{bold}</NoteText></strong>;
  if (italic) return <em><NoteText>{italic}</NoteText></em>;
  return <code className="mono cl-code">{code}</code>;
}

const KINDS = ['Added', 'Changed', 'Security', 'Performance', 'Stability', 'Fixed', 'Removed'];
/** A group's kind as the changelog names it (Added, Fixed…), in the language in use. */
export const kindName = (kind: string): string => (KINDS.includes(kind) ? t(`changelog_text.kind.${kind}`) : kind);

const DAY: Intl.DateTimeFormatOptions = { year: 'numeric', month: 'long', day: 'numeric' };

function dayOf(iso: string | null | undefined): Date | null {
  const d = /^\d{4}-\d{2}-\d{2}$/.test(iso || '') ? new Date(iso + 'T12:00:00') : null;
  return d && !isNaN(d.getTime()) ? d : null;
}

export function longDate(iso: string | null | undefined): string {
  return dayOf(iso)?.toLocaleDateString(lang(), DAY) ?? (iso || '');
}

/** "September 25 – 28, 2026": the locale decides what the two days share; one day reads as one. */
export function days(first: string | null | undefined, last: string | null | undefined): string {
  const from = dayOf(first), to = dayOf(last);
  if (!from || !to || first === last) return longDate(last || first);
  return new Intl.DateTimeFormat(lang(), DAY).formatRange(from, to);
}
