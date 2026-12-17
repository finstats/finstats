import { useRef } from 'react';

/** The last `value` there was, for a page's heading: it keeps its name while what is under it could not be loaded. */
export function useKept<T>(value: T | undefined): T | undefined {
  const kept = useRef(value);
  if (value !== undefined) kept.current = value;
  return kept.current;
}
