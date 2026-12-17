// The year being shown and whose it is: what every chapter of the page and every scene of the story reads.

import { createContext, useContext } from 'react';
import { t } from '@/lib/i18n';
import type { Me } from '@/lib/state';
import type { Recap } from './types';

/** Whom the words are said to. Your own recap speaks to you; an administrator looking at somebody else's reads about them
 *  by name. Such a text has a form for each: t(`….hero_title.${voice.form}`, { name: voice.who }). */
export interface Voice {
  form: 'you' | 'user' | 'server';
  /** The name, where it is not you. */
  who: string;
}

export function voiceOf({ scope }: Recap, me: Me | null): Voice {
  if (scope.kind === 'server') return { form: 'server', who: scope.server_name || t('pages.recap.this_server') };
  if (!scope.user_id || scope.user_id === me?.id) return { form: 'you', who: '' };
  return { form: 'user', who: scope.user_name || t('pages.recap.this_user') };
}

/** The period as a person reads it: the year, or "Last 12 months" (the answer's `last12` is an id, never shown). */
export const periodOf = ({ year }: Pick<Recap, 'year'>) => (year === 'last12' ? t('pages.recap.last_12_months') : String(year));

export interface Year { recap: Recap; voice: Voice }

const Shown = createContext<Year | null>(null);
export const YearProvider = Shown.Provider;
export const useYear = (): Year => useContext(Shown)!;
