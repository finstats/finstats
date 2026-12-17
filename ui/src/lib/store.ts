// What this browser keeps (localStorage), and small shared values the app redraws for.

import { useSyncExternalStore } from 'react';

/** localStorage, where a blocked one (private mode) is an empty one. */
export const store = {
  get(key: string): string | null { try { return localStorage.getItem(key); } catch { return null; } },
  set(key: string, value: string): void { try { localStorage.setItem(key, value); } catch { /* not kept */ } },
  remove(key: string): void { try { localStorage.removeItem(key); } catch { /* nothing was kept */ } },
};

/** A value outside the components that some of them show. `useShared(it)` reads it and draws again when it is set. */
export interface Shared<T> {
  get(): T;
  set(value: T): void;
  subscribe(fn: () => void): () => void;
}

export function shared<T>(value: T): Shared<T> {
  const listeners = new Set<() => void>();
  return {
    get: () => value,
    set(next) { value = next; for (const fn of [...listeners]) fn(); },
    subscribe(fn) { listeners.add(fn); return () => { listeners.delete(fn); }; },
  };
}

export const useShared = <T,>(it: Shared<T>): T => useSyncExternalStore(it.subscribe, it.get);
