import { t } from '@/lib/i18n';

/** One of the things a chart stacks or lists side by side. */
export interface Series {
  key: string;
  label: string;
  /** A token, so it goes on through `style`: an SVG attribute does not read one. */
  color: string;
}

export const TYPES: Series[] = [
  { key: 'Movie', label: t('charts.types.movies'), color: 'var(--series-1)' },
  { key: 'Episode', label: t('charts.types.episodes'), color: 'var(--series-2)' },
  { key: 'Audio', label: t('charts.types.music'), color: 'var(--series-3)' },
  { key: 'Other', label: t('common.other'), color: 'var(--series-4)' },
];

/** Time in company against time alone: its own two colours, never a media type's. */
export const TOGETHER: Series[] = [
  { key: 'together', label: t('charts.together'), color: 'var(--single)' },
  { key: 'alone', label: t('charts.alone'), color: 'var(--alone)' },
];

export const METHODS: Series[] = [
  { key: 'DirectPlay', label: t('play_method.DirectPlay'), color: 'var(--series-1)' },
  { key: 'DirectStream', label: t('play_method.DirectStream'), color: 'var(--series-2)' },
  { key: 'Transcode', label: t('play_method.Transcode'), color: 'var(--series-3)' },
];

/** A chart of one thing has one colour. */
export const SINGLE = 'var(--single)';
