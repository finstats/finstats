import { Accent, Chapter } from '@/recap/chapter';
import { useYear } from '@/recap/year';
import { lang, t, tNode } from '@/lib/i18n';

const KNOWN = [
  'night_owl', 'early_bird', 'music_lover', 'weekend_warrior', 'binge_watcher', 'movie_buff', 'creature_of_habit',
];

/** Its name, and whether it is "a" or "an". A server newer than this page may know one this page has no words for: then its
 *  own title, by its first letter. */
function wordsFor({ key, title }: { key: string; title?: string }): { name: string; article: string } {
  if (KNOWN.includes(key)) return { name: t(`pages.recap.persona.name.${key}`), article: key };
  const name = title || t('pages.recap.persona.name.creature_of_habit');
  return { name, article: /^[aeiou]/i.test(name) ? 'other_an' : 'other' };
}

export function Persona() {
  const { recap: { persona }, voice } = useYear();
  if (!persona) return null;

  const { name, article } = wordsFor(persona);
  const said = <Accent>{name.toLocaleLowerCase(lang())}</Accent>;
  const called = tNode(`pages.recap.persona.article.${article}`, { persona: said });
  return (
    <Chapter
      id="persona"
      icon="sparkle"
      eyebrow={t('pages.recap.persona_eyebrow')}
      mark={name}
      className="rc-persona"
      title={tNode(`pages.recap.persona_title.${voice.form}`, { name: voice.who, persona: <>{called}</> })}
      lead={persona.line && <>{persona.line}{t('pages.recap.full_stop')}</>}
    />
  );
}
