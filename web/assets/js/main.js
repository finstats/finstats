// FinStats SPA entry point. A browser wears one of two layouts (Settings → Appearance; theme.js has marked which before
// the first paint), and only that layout's modules are loaded: Simple mode never fetches the half of FinStats it leaves out.
// The words come first: every page module may say t('…') as it is evaluated, so the catalogue of the language this
// browser reads in is in use before either layout is imported.

import { loadLanguage, t } from './i18n.js';

await loadLanguage();
import(document.documentElement.dataset.layout === 'simple' ? './simple/app.js' : './app.js').catch(() => {
  // One of the layout's files did not arrive (the server was being swapped under an open tab): the spinner would turn for
  // good. Built by hand, since the module that builds everything else may be the one that failed.
  const app = document.getElementById('app'), said = document.createElement('h1'), again = document.createElement('button');
  if (!app) return;
  said.className = 'auth-title'; said.textContent = t('boot.not_responding');
  again.type = 'button'; again.className = 'fui-button fui-button--primary'; again.textContent = t('common.try_again');
  again.addEventListener('click', () => location.reload());
  const box = document.createElement('div'), main = document.createElement('main');
  box.className = 'auth-card'; box.append(said, again);
  main.className = 'bare'; main.append(box);
  app.replaceChildren(main);
});
