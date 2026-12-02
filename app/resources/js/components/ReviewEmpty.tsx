import { Link } from '@inertiajs/react';
import Logo from '@/components/Logo';
import ScanButton from '@/components/ScanButton';
import { GroupSkeletons } from '@/components/Skeleton';
import { secondaryButton } from '@/components/styles';
import { isBusy } from '@/components/useLibraryProgress';
import type { Library, LibraryProgress, Paginator, ReviewGroup } from '@/types';

interface Props {
    library: Library;
    progress: LibraryProgress;
    groups: Paginator<ReviewGroup>;
}

function words({ library, progress, groups }: Props): { title: string; text: string } {
    if (groups.total > 0) return { title: 'Nothing on this page', text: 'There are fewer groups than there were.' };
    if (progress.status === 'idle') {
        return { title: 'Not scanned yet', text: 'Scanning only reads your photos.' };
    }
    if (progress.status === 'error') {
        return { title: 'Nothing to show yet', text: 'Once the problem above is sorted out, scan again.' };
    }
    if (library.last_batch?.status === 'applied') {
        return { title: 'All done here', text: 'Nothing else is waiting for review.' };
    }
    return {
        title: 'Nothing to review',
        text: 'No bursts or duplicates here. You can change the grouping settings on the Libraries page.',
    };
}

/** Review with no group to show. */
export default function ReviewEmpty(props: Props) {
    const { library, progress, groups } = props;

    // The progress bar above says what is going on.
    if (groups.total === 0 && isBusy(progress.status) && !progress.stalled) return <GroupSkeletons count={1} />;

    const { title, text } = words(props);

    return (
        <div className="flex flex-col items-center gap-4 py-20 text-center">
            <Logo className="size-14" />
            <div className="flex flex-col gap-1">
                <h2 className="text-xl font-semibold">{title}</h2>
                <p className="max-w-md text-balance text-neutral-500 dark:text-neutral-400">{text}</p>
            </div>
            <div className="flex flex-wrap justify-center gap-2">
                {groups.total === 0 && progress.status === 'idle' && (
                    <ScanButton id={library.id} label="Scan" primary />
                )}
                <Link href={groups.total === 0 ? '/' : groups.first_page_url} className={secondaryButton}>
                    {groups.total === 0 ? 'Back to libraries' : 'Go to the first page'}
                </Link>
            </div>
        </div>
    );
}
