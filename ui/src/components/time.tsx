// A moment and a length of time, as a page writes them: rounded, with the exact value when pointed at.

import { dateTime, duration, durationExact, relTime } from '@/lib/format';

export interface RelTimeProps {
  /** Seconds since 1970; none is "Never". */
  at: number | null | undefined;
  className?: string;
}

/** "3 hours ago". A table sorts it by the moment it is. */
export function RelTime({ at, className = 'mono' }: RelTimeProps) {
  return (
    <time className={className || undefined} title={dateTime(at)} dateTime={at ? new Date(at * 1000).toISOString() : ''}>
      {relTime(at)}
    </time>
  );
}

export interface DurationProps {
  seconds: number | null | undefined;
  className?: string;
}

/** "3h 12m". */
export function Duration({ seconds, className = 'mono' }: DurationProps) {
  return <span className={className || undefined} title={durationExact(seconds)}>{duration(seconds)}</span>;
}
