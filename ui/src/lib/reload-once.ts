// A module asked for when it is needed may be gone: its name carries a hash of what is in it, so in a tab left open
// across an update the old names lead nowhere. The address is already the page that was asked for, so reading the page
// again opens it with the new names. Once, and never in a loop.

const KEY = 'finstats.reloadedFor';

interface Failure {
  /** The address the module was asked for at, and the one the tab shows now. */
  asked: string;
  now: string;
  /** The address the page was last read again for; undefined where nothing can be remembered (storage blocked). */
  reloadedFor: string | null | undefined;
  online: boolean;
}

/** Whether reading the page again may bring a module that did not come. Not where it was just tried, not offline, not
 *  where it could not be known that it was tried, and not once the reader has gone on to another page. */
export const worthReloading = ({ asked, now, reloadedFor, online }: Failure): boolean =>
  online && asked === now && reloadedFor !== undefined && reloadedFor !== asked;

function reloadedFor(): string | null | undefined {
  try { return sessionStorage.getItem(KEY); } catch { return undefined; }
}
/** Answers whether it will be remembered. */
function remember(address: string): boolean {
  try { sessionStorage.setItem(KEY, address); } catch { return false; }
  return reloadedFor() === address;
}
function forget(): void {
  try { sessionStorage.removeItem(KEY); } catch { /* nothing was kept */ }
}

/** What `load` imports. If it cannot be had the page is read again, once, and this never answers; after that it fails. */
export async function importOrReload<T>(load: () => Promise<T>): Promise<T> {
  const asked = location.href;
  try {
    const module = await load();
    forget();
    return module;
  } catch (e) {
    const failure = { asked, now: location.href, reloadedFor: reloadedFor(), online: navigator.onLine };
    if (!worthReloading(failure) || !remember(asked)) throw e;
    location.reload();
    return new Promise(() => {});   // the page is on its way out: nothing is said meanwhile
  }
}
