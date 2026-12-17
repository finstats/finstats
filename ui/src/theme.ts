// What this browser chose, applied before the first paint: a classic script in <head>, so it blocks, where a module
// would run after the page had already been painted in the device's colours. Storage may be blocked (private mode):
// each choice is then left to the device, or to what main.ts decides by itself.

export {};   // its names are its own

const root = document.documentElement;
const stored = (key: string): string | null => {
  try { return localStorage.getItem(key); } catch { return null; }
};

// The theme. Nothing stored means "follow the device", which app.css does by itself. lib/state.ts reads and writes the
// same key.
const theme = stored('finstats.theme');
if (theme === 'light' || theme === 'dark') root.dataset.theme = theme;

// The layout (lib/state.ts): Simple mode's look is in a stylesheet of its own, under [data-layout="simple"], and main.ts
// loads that layout's modules from it. The stylesheet is written here, parser-inserted after app.css, so it holds the
// first paint as the others do and a FinStats browser never fetches it.
// A public profile (public.html, data-page="public") stands outside the app, and is seen as anyone sees it.
if (stored('finstats.layout') === 'simple' && root.dataset.page !== 'public') {
  root.dataset.layout = 'simple';
  document.write('<link rel="stylesheet" href="/assets/simple-tokens.css"><link rel="stylesheet" href="/assets/simple.css">');
}

// The words of the language this browser reads in (lib/i18n.tsx decides the same way, and LANGUAGES there is this list):
// fetched while the rest of the page loads, so main.ts finds them already here, with British English beside a language
// nobody here checks (what it lacks is said in that). <html lang> is set now, for the first paint's hyphenation and
// screen readers.
const LANGUAGES = [
  'en-GB', 'en-US', 'nb-NO', 'nn-NO', 'da-DK', 'de-DE', 'es-ES', 'fi-FI', 'fr-FR', 'hi-IN', 'is-IS', 'it-IT', 'ja-JP', 'ko-KR',
  'nl-NL', 'pl-PL', 'pt-BR', 'ru-RU', 'sv-SE', 'tr-TR', 'uk-UA', 'zh-CN', 'zh-TW',
];
const CHECKED = LANGUAGES.slice(0, 4);

function languageOf(raw: string | null): string | null {
  const tag = String(raw || '').toLowerCase();
  const [language, ...rest] = tag.split('-');
  const exact = LANGUAGES.find((known) => known.toLowerCase() === tag);
  if (exact) return exact;
  if (language === 'nb' || language === 'no') return 'nb-NO';
  if (language === 'nn') return 'nn-NO';
  if (language === 'en') return rest.length ? 'en-GB' : 'en-US';
  if (language === 'zh') return rest.some((part) => ['hant', 'tw', 'hk', 'mo'].includes(part)) ? 'zh-TW' : 'zh-CN';
  return LANGUAGES.find((known) => known.split('-')[0] === language) ?? null;
}

const asked = [stored('finstats.language'), ...(navigator.languages || [navigator.language])];
const language = asked.map(languageOf).find(Boolean) ?? 'en-US';
root.lang = language;
for (const tag of CHECKED.includes(language) ? [language] : [language, 'en-GB']) {
  document.write(`<link rel="preload" href="/assets/i18n/${tag}.json" as="fetch" crossorigin="anonymous">`);
}
