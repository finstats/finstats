import { upToOneDecimal } from '@/lib/format';

/** Hours to arrive and gigabytes a day are worked out to one decimal. */
export const tenth = (value: number | null | undefined): string => upToOneDecimal.format(value ?? 0);
