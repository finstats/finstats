import { Avatar } from '@/components/media';
import { Accent, Chapter, orStop, PosterRow, PosterRowItem } from '@/recap/chapter';
import { hoursOf, pluralOf, rounded } from '@/recap/format';
import { useYear } from '@/recap/year';
import { pct } from '@/lib/format';
import { t, tNode } from '@/lib/i18n';

/** Evenings in company. Companions are named here, in the app, and never on a card. */
export function Together() {
  const { recap: { together }, voice } = useYear();
  if (!together?.evenings) return null;

  const { evenings, share, companions = [], people_in_company: people, top_title: top } = together;
  const hours = hoursOf(together.together_s);
  const counted = <strong>{tNode(`pages.recap.hours.${pluralOf(hours)}`, { count: rounded(hours) })}</strong>;
  return (
    <Chapter
      id="together"
      icon="together"
      eyebrow={t('nav.together')}
      mark={t('pages.recap.together_mark')}
      title={tNode('pages.recap.together_title', {
        evenings: <Accent>{t('pages.recap.evenings', { count: evenings })}</Accent>,
      })}
      lead={<>
        {tNode('pages.recap.together_lead', { hours: counted })}
        {orStop(!!share && t(`pages.recap.together_share.${voice.form}`, { name: voice.who, pct: pct(share) }))}
      </>}
    >
      {companions.length > 0 && (
        <div>
          <h3 className="rc-subhead">{t(`pages.recap.watched_with.${voice.form}`, { name: voice.who })}</h3>
          <ul className="rc-chips">
            {companions.map((person) => (
              <li key={person.user_id} className="rc-chip">
                <a className="rc-link rc-person" href={`/users/${person.user_id}`}>
                  <Avatar id={person.user_id} name={person.user_name} size={22} hasImage={person.has_image} />
                  <span className="rc-chip-name">{person.user_name}</span>
                </a>
                <span className="rc-chip-val mono">{t('pages.recap.evenings', { count: person.evenings })}</span>
              </li>
            ))}
          </ul>
        </div>
      )}
      {!!people && <p className="rc-note">{t('pages.recap.people_in_company', { count: people })}</p>}
      {top && (
        <div className="rc-once">
          <h3 className="rc-subhead">{t('pages.recap.together_top')}</h3>
          <PosterRow>
            <PosterRowItem
              image={top.image_item_id}
              name={top.name}
              href={`/items/${top.id}`}
              note={t('pages.recap.evenings', { count: top.evenings })}
            />
          </PosterRow>
        </div>
      )}
    </Chapter>
  );
}
