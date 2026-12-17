// What the axes say, and how a figure is written.

import { duration, num } from '@/lib/format';
import { t } from '@/lib/i18n';

export type Metric = 'plays' | 'watch_s';
export const written = (metric: Metric, value: number) => (metric === 'plays' ? t('terms.play', { count: value }) : duration(value));

/** Steps of time somebody would count in, in seconds: a minute, five, half an hour, six hours, a day. */
export const TIME_STEPS = [
  60, 120, 300, 600, 900, 1800,
  3600, 7200, 10800, 21600, 43200, 86400,
  172800, 360000, 720000, 1800000, 3600000,
];

/** 0, step, 2 × step … up to the first that covers `max`. */
export function steps(max: number, step: number): number[] {
  const ticks: number[] = [];
  for (let v = 0; v < max + step * 0.999; v += step) ticks.push(Math.round(v * 1000) / 1000);
  return ticks;
}

/** Whole round numbers up to the first that covers `max`, around four of them. */
export function countTicks(max: number): number[] {
  if (max <= 0) return [0, 1];
  const raw = max / 4;
  const magnitude = 10 ** Math.floor(Math.log10(raw));
  const step = [1, 2, 2.5, 5, 10].map((m) => m * magnitude).find((s) => s >= raw) ?? 10 * magnitude;
  return [...new Set(steps(max, step).map(Math.ceil))];
}

/** Lengths of time up to the first that covers `max`, at most six of them. */
export function timeTicks(max: number): number[] {
  const longest = TIME_STEPS[TIME_STEPS.length - 1]!;
  return steps(max, TIME_STEPS.find((step) => max / step <= 5) ?? Math.ceil(max / 5 / longest) * longest);
}

/** A counted phrase ("3 plays") as a tooltip writes it: the number, and the words after it. */
export function counted(key: string, count: number): [value: string, words: string] {
  const text = t(key, { count }), figure = num(count);
  return text.startsWith(figure) ? [figure, text.slice(figure.length).trim()] : [text, ''];
}
