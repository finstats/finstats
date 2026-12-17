// Where the web UI begins. A browser wears one of two layouts (Settings → Appearance; theme.ts has marked which before
// the first paint), and only that layout's modules are loaded: Simple mode never fetches the half of FinStats it leaves out.
// The words come first: every page module may say t('…') as it is evaluated, so the catalogue of the language this
// browser reads in is in use before either layout is imported.

import './lib/guard';
import { loadLanguage, t } from './lib/i18n';

loadLanguage()
  .then(() => (document.documentElement.dataset.layout === 'simple' ? import('./simple/app') : import('./app')))
  .catch((e) => {
    console.error(e);
    sayItFailed();
  });

/** One of the layout's files did not arrive (the server was being swapped under an open tab): the spinner would turn for
 *  good. Built by hand, since the module that draws everything else may be the one that failed. */
function sayItFailed(): void {
  const main = document.createElement('main'), box = document.createElement('div'), said = document.createElement('h1'), again = document.createElement('button');
  main.className = 'bare';
  box.className = 'auth-card';
  said.className = 'auth-title';
  said.textContent = t('boot.not_responding');
  again.type = 'button';
  again.className = 'fui-button fui-button--primary';
  again.textContent = t('common.try_again');
  again.addEventListener('click', () => location.reload());
  box.append(said, again);
  main.append(box);
  document.getElementById('app')?.replaceChildren(main);
}
