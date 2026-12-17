import { useState } from 'react';
import { Segmented } from '@/components/ui/segmented';
import { Poster } from '@/components/media';
import { Accent, Chapter, orStop } from '@/recap/chapter';
import { useYear } from '@/recap/year';
import { duration, durationExact } from '@/lib/format';
import { t, tNode } from '@/lib/i18n';

const TABS = [
  { value: 'actors', label: t('pages.recap.tab_actors') },
  { value: 'directors', label: t('pages.recap.tab_directors') },
] as const;

/** The actors or the directors of the year; the headline follows whichever is showing. */
export function People() {
  const { people } = useYear().recap;
  const tabs = TABS.filter(({ value }) => people[value].length);
  const [tab, setTab] = useState(tabs[0]?.value);
  const [first] = people[tab ?? 'actors'];
  if (!tab || !first) return null;

  const person = <Accent>{first.name}</Accent>;
  const counted = {
    time: <strong>{duration(first.watch_s)}</strong>,
    titles: <strong>{t('terms.title', { count: first.titles })}</strong>,
  };
  const acted = tab === 'actors';
  return (
    <Chapter
      id="people"
      icon="users"
      eyebrow={t('pages.recap.people')}
      mark={t('pages.recap.people_mark')}
      title={acted ? tNode('pages.recap.actor_title', { person }) : tNode('pages.recap.director_title', { person })}
      lead={<>
        {acted ? tNode('pages.recap.actor_lead', counted) : tNode('pages.recap.director_lead', counted)}
        {orStop(first.top_title && t('pages.recap.people_most', { title: first.top_title }))}
      </>}
    >
      {tabs.length > 1 && <Segmented label={t('pages.recap.who')} value={tab} options={[...tabs]} onChange={setTab} />}
      <ol className="rc-people">
        {people[tab].map((each, i) => (
          <li key={each.id}>
            <a className="rc-person" href={`/people/${each.id}`}>
              <span className="rc-person-n mono" aria-hidden="true">.{String(i + 1).padStart(2, '0')}</span>
              <Poster id={each.has_image ? each.id : null} name={each.name} width={300} className="rc-person-photo" />
              <span className="rc-person-name">{each.name}</span>
              <span className="rc-person-sub mono" title={durationExact(each.watch_s)}>
                {`${duration(each.watch_s)} · ${t('terms.title', { count: each.titles })}`}
              </span>
            </a>
          </li>
        ))}
      </ol>
    </Chapter>
  );
}
