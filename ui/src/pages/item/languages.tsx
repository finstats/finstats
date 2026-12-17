import { Card } from '@/components/ui/card';
import { languageName, num } from '@/lib/format';
import { lang, t } from '@/lib/i18n';
import { isPartial, type Item, type Language, type Languages, languagesOf, needsCard } from './item';

/** Every language, when the head of the page could not say it all: the complete ones as a list, the others with how far
 *  they go. */
export function LanguagesCard({ item }: { item: Item }) {
  const languages = languagesOf(item);
  if (!needsCard(languages)) return null;
  return (
    <Card
      id="languages"
      className="card-langs"
      tabIndex={-1}   // "+n more" moves the focus here, so a keyboard goes on from the list it asked for
      title={t('pages.item.languages')}
      sub={languages.total == null
        ? t('pages.item.tracks_in_file')
        : t('pages.item.across_episodes', { total: languages.total })}
    >
      <div className="grid-2">
        <Group of={languages} kind="audio" label={t('pages.item.audio')} />
        <Group of={languages} kind="subtitles" label={t('pages.item.subtitles')} />
      </div>
    </Card>
  );
}

interface GroupProps { of: Languages; kind: 'audio' | 'subtitles'; label: string }

function Group({ of, kind, label }: GroupProps) {
  const list = of[kind];
  if (!list.length) return null;
  const partial = list.filter((language) => isPartial(of, language));
  const whole = list
    .filter((language) => !isPartial(of, language))
    .sort((a, b) => languageName(a.code).localeCompare(languageName(b.code), lang()));
  const data = ({ code, episodes }: Language) => ({
    'data-kind': kind,
    'data-lang': code,
    'data-episodes': episodes ?? undefined,
  });

  return (
    <div className="lang-group">
      <h3 className="lang-group-title">
        {label}
        <span className="lang-group-count mono">{num(list.length)}</span>
      </h3>
      {whole.length > 0 && partial.length > 0 && (
        <p className="lang-sub">
          {t('pages.item.in_all_episodes', { total: of.total })}
        </p>
      )}
      {whole.length > 0 && (
        <ul className="fui-chip__set lang-chips">
          {whole.map((language) => (
            <li key={language.code} className="fui-chip" {...data(language)}>{languageName(language.code)}</li>
          ))}
        </ul>
      )}
      {partial.length > 0 && (
        <>
          <p className="lang-sub">
            {whole.length ? t('pages.item.in_some') : t('pages.item.in_some_of', { total: of.total })}
          </p>
          <ul className="lang-bars">
            {partial.map((language) => (
              <li key={language.code} {...data(language)}>
                <Reach seen={language.episodes!} total={of.total!} name={languageName(language.code)} />
              </li>
            ))}
          </ul>
        </>
      )}
    </div>
  );
}

function Reach({ name, seen, total }: { name: string; seen: number; total: number }) {
  return (
    <>
      <span className="lang-name">{name}</span>
      <span className="lang-track" aria-hidden="true">
        <span className="lang-fill" style={{ width: `${Math.max(2, (seen / total) * 100)}%` }} />
      </span>
      <span className="lang-count mono">{t('pages.item.of_total', { seen, total })}</span>
    </>
  );
}
