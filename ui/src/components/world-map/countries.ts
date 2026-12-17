import { lang } from '@/lib/i18n';

let regions: Intl.DisplayNames | null | undefined;

/** A country's name in the language in use, by its ISO code; `fallback` (the name as given) when there is no code or no
 *  name for it. */
export function countryName(code: string | null | undefined, fallback?: string | null): string {
  const given = fallback || code || '';
  if (!code) return given;
  try {
    regions ??= new Intl.DisplayNames([lang()], { type: 'region', fallback: 'none' });
    return regions.of(code.toUpperCase()) || given;
  } catch {
    return given;   // not a well-formed code
  }
}
