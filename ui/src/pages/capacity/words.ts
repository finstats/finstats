// Capacity's findings and figures in words.

import { bytes, duration } from '@/lib/format';
import { lang, t } from '@/lib/i18n';
import type { Stamp } from '@/lib/types';
import type { Dismissible } from '@/pages/health/finding';

export interface CapacityFinding extends Dismissible {
  kind: string;
  found_at: Stamp;
  /** What was measured: other things for each kind. */
  evidence?: Record<string, any> | null;
}

const conjunction = new Intl.ListFormat(lang(), { type: 'conjunction' });
export const and = (list: string[]): string => conjunction.format(list);

/** "about 9 months"; under one, "under a month"; past two years, in years, since a pace that far out is a rough guide. */
export function monthsLeft(months: number): string {
  if (months < 1) return t('pages.capacity.left.under_a_month');
  if (months < 1.5) return t('pages.capacity.left.about_a_month');
  if (months < 24) return t('pages.capacity.left.months', { count: Math.round(months) });
  return t('pages.capacity.left.years', { count: Math.round(months / 12) });
}

/** One finding in a sentence, from its evidence. */
export function describe({ kind, evidence }: CapacityFinding): string {
  const e = evidence ?? {};
  switch (kind) {
    case 'software_transcodes':
      return [
        t('pages.capacity.describe.software_transcodes.transcoded', { count: e.transcodes, days: e.days, plays: e.plays }),
        e.unsaid
          ? t('pages.capacity.describe.software_transcodes.software_unsaid', {
            software: e.software,
            unsaid: e.unsaid,
            most: e.most_at_once,
          })
          : t('pages.capacity.describe.software_transcodes.software', { software: e.software, most: e.most_at_once }),
        t('pages.capacity.describe.software_transcodes.where'),
      ].join(' ');
    case 'scan_busy':
      return [
        t(e.duty_pct >= 100 ? 'pages.capacity.describe.scan_busy.always' : 'pages.capacity.describe.scan_busy.share', {
          interval: duration(e.interval_s),
          last: duration(e.last_duration_s),
          pct: e.duty_pct,
          count: e.items,
        }),
        t('pages.capacity.describe.scan_busy.where'),
      ].join(' ');
    case 'runway':
      return t('pages.capacity.describe.runway', {
        free: bytes(e.free_bytes),
        added: bytes(e.added_per_month),
        count: e.window_months,
        libraries: and(e.libraries ?? []),
        left: monthsLeft(e.months_left),
      });
    default:
      return '';
  }
}
