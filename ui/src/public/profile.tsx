// A published profile, for a reader without an account. It is a page of its own, outside the app: nothing here knows
// about signing in, so nothing here can send a stranger to /login or ask for more than the one answer.

import '@/lib/guard';
import { loadLanguage } from '@/lib/i18n';

// The words first: the charts and every formatter write in the language in use from the moment they are evaluated.
loadLanguage()
  .then(() => import('./page'))
  .then(({ show }) => show(document.getElementById('public')!))
  .catch((e) => console.error(e));
