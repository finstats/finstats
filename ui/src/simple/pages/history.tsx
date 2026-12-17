import { Icon } from '@/components/ui/icon';
import { useTitle } from '@/lib/hooks';
import { t } from '@/lib/i18n';
import { HistoryList } from '@/simple/history';

/** Simple mode's History: every play this person may see, newest first, in one table. */
export function HistoryPage() {
  useTitle(t('simple.nav.history'));
  return (
    <div id="simple-history">
      <HistoryList
        id="simple-history"
        heading={<h1 className="simple-page-title"><Icon name="repeat" size={20} />{t('simple.nav.history')}</h1>}
      />
    </div>
  );
}
