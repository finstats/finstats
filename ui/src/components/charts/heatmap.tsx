import { Heatmap as Grid } from '@/components/ui/heatmap';
import { duration } from '@/lib/format';
import { lang, t } from '@/lib/i18n';
import type { HeatmapData } from '@/lib/types';
import { EmptyPlot } from './plot';
import { counted, type Metric } from './scale';

// Monday first, as the rows come; 1 January 2024 was a Monday.
const weekdays = (weekday: 'short' | 'long') => {
  const format = new Intl.DateTimeFormat(lang(), { weekday });
  return Array.from({ length: 7 }, (_, i) => format.format(new Date(2024, 0, 1 + i)));
};
export const DAYS = weekdays('short');
const DAYS_LONG = weekdays('long').map((day) => day.charAt(0).toLocaleUpperCase(lang()) + day.slice(1));
export const HOURS = Array.from({ length: 24 }, (_, hour) => hour);
export const two = (hour: number) => String(hour).padStart(2, '0');
const HOUR_NAMES = HOURS.map(two);

export interface HeatmapProps {
  data: HeatmapData | null | undefined;
  metric?: Metric;
}

/** When in the week things are watched: an hour a cell, darker the more there was. FinUI's heatmap, across the card's
 *  width; FinMotion moves each hour from the colour it had when the range changes. */
export function Heatmap({ data, metric = 'plays' }: HeatmapProps) {
  const grid = data?.[metric];
  const max = Math.max(0, ...(grid ?? []).flat());
  if (!data || !grid || max <= 0) return <EmptyPlot className="heat" label={t('charts.heat_aria')}>{t('plays_table.empty_range')}</EmptyPlot>;
  return (
    <Grid
      label={t('charts.heat_aria')}
      rows={DAYS}
      cols={HOUR_NAMES}
      values={DAYS.map((_, day) => HOURS.map((hour) => grid[day]?.[hour] || 0))}
      fill
      every={3}
      read={(day, hour) => {
        const [plays, playsWords] = counted('terms.play', data.plays?.[day]?.[hour] || 0);
        return {
          title: `${DAYS_LONG[day]} ${two(hour)}:00–${two((hour + 1) % 24)}:00`,
          rows: [
            { value: plays, label: playsWords },
            { value: duration(data.watch_s?.[day]?.[hour]), label: t('charts.watched') },
          ],
        };
      }}
    />
  );
}
