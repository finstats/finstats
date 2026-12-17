import { t } from '@/lib/i18n';
import { store } from '@/lib/store';

/** What Simple mode's rankings and charts count: plays, or the time they lasted. One choice for Home and Graphs. */
export type Measure = 'plays' | 'duration';

const KEY = 'finstats.simpleBy';
export const MEASURES: { value: Measure; label: string }[] = [
  { value: 'plays', label: t('simple.home.measure.plays') },
  { value: 'duration', label: t('simple.home.measure.duration') },
];

const isMeasure = (value: string | null): value is Measure => value === 'plays' || value === 'duration';
/** The address first, then this browser's last choice, then plays. */
export const readMeasure = (query: URLSearchParams): Measure => [query.get('by'), store.get(KEY)].find(isMeasure) ?? 'plays';
export const saveMeasure = (by: Measure) => store.set(KEY, by);
