import { useCallback, useEffect, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { toast } from 'react-toastify';
import { ChevronDown, ChevronRight, Globe } from 'lucide-react';
import Text from '../ui/Text';
import { TextColors, TextVariants } from '../../types/typography';
import MediaWikiFieldsEditor from './MediaWikiFieldsEditor';
import { getMediaWikiMetadata, MediaWikiFields, MediaWikiPatch, setMediaWikiMetadata } from './mediawikiApi';

interface MediaWikiSectionProps {
  /** The images shown and written to (the selection). */
  paths: string[];
}

interface LoadedRecords {
  /** The selection the records belong to. */
  selection: string;
  records: MediaWikiFields[];
}

const NO_RECORDS: MediaWikiFields[] = [];

/** The MediaWiki metadata of the selected images, in the metadata panel. */
export default function MediaWikiSection({ paths }: MediaWikiSectionProps) {
  const { t } = useTranslation();
  const [isOpen, setIsOpen] = useState(false);
  const [loaded, setLoaded] = useState<LoadedRecords | null>(null);
  const selection = paths.join('\n');
  const selectionRef = useRef(selection);
  selectionRef.current = selection;
  // Records of another selection are never shown: until the right ones are here, the fields are empty and locked.
  const current = loaded?.selection === selection ? loaded : null;

  const load = useCallback(async (wanted: string) => {
    const records = wanted ? await getMediaWikiMetadata(wanted.split('\n')) : [];
    // An answer that arrives after the selection changed is dropped.
    if (selectionRef.current === wanted) setLoaded({ selection: wanted, records });
  }, []);

  useEffect(() => {
    if (!isOpen) return;
    load(selection).catch((error) => toast.error(t('mediawiki.loadFailed', { error: String(error) })));
  }, [isOpen, load, selection, t]);

  const handlePatch = async (patch: MediaWikiPatch) => {
    try {
      await setMediaWikiMetadata(selection.split('\n'), patch);
    } catch (error) {
      toast.error(t('mediawiki.saveFailed', { error: String(error) }));
    }
    // Reload either way: after a refusal the fields return to what is stored.
    try {
      await load(selection);
    } catch (error) {
      console.error(`Failed to reload the MediaWiki metadata: ${error}`);
    }
  };

  return (
    <div>
      <Text variant={TextVariants.heading} className="mb-3">
        {t('mediawiki.title')}
      </Text>
      <div className="bg-surface rounded-xl overflow-hidden">
        <button
          onClick={() => setIsOpen(!isOpen)}
          className="w-full flex items-center justify-between p-3 hover:bg-card-active transition-colors"
        >
          <Text as="span" variant={TextVariants.label} color={TextColors.primary} className="flex items-center gap-2">
            <Globe size={16} /> {t('mediawiki.commonsDetails')}
          </Text>
          <Text color={TextColors.secondary}>{isOpen ? <ChevronDown size={16} /> : <ChevronRight size={16} />}</Text>
        </button>
        {isOpen && (
          <div className="px-3 pb-3 pt-2 border-t border-surface/50 flex flex-col gap-3">
            {paths.length > 1 && (
              <Text variant={TextVariants.small} color={TextColors.secondary}>
                {t('mediawiki.multiSelection', { count: paths.length })}
              </Text>
            )}
            <MediaWikiFieldsEditor
              records={current?.records ?? NO_RECORDS}
              recordsKey={selection}
              level="image"
              onPatch={handlePatch}
              disabled={!current}
            />
          </div>
        )}
      </div>
    </div>
  );
}
