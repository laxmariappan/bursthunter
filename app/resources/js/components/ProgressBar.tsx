import { formatCount, plural } from '@/lib/format';
import type { LibraryKind, LibraryProgress } from '@/types';

function describe({ status, progress_done: done, progress_total: total }: LibraryProgress, kind: LibraryKind): string {
    const folder = kind === 'folder';

    if (status === 'grouping') return 'Grouping similar shots…';
    if (status === 'applying') {
        if (total === 0) return 'Getting ready to apply…';
        return folder
            ? `Moving ${plural(total, 'photo')} to _bursthunter_review…`
            : `Adding ${plural(total, 'photo')} to an album in Photos…`;
    }
    if (status === 'undoing') return folder ? 'Putting your photos back…' : 'Removing BurstHunter’s albums…';
    if (total > 0) return `Analysing ${formatCount(done)} of ${plural(total, 'new or changed photo')}`;
    return 'Looking for new photos…';
}

export default function ProgressBar({ progress, kind }: { progress: LibraryProgress; kind: LibraryKind }) {
    const { status, progress_done: done, progress_total: total } = progress;
    const percent = status === 'scanning' && total > 0 ? Math.min(100, Math.round((done / total) * 100)) : undefined;
    const label = describe(progress, kind);
    const changing = status === 'applying' || status === 'undoing';

    return (
        <div className="flex flex-col gap-2">
            <div
                role="progressbar"
                aria-label={label}
                aria-valuemin={0}
                aria-valuemax={100}
                aria-valuenow={percent}
                className="h-1.5 overflow-hidden rounded-full bg-neutral-200 dark:bg-white/10"
            >
                <div
                    className={`h-full rounded-full bg-sky-500 transition-[width] duration-500 ${percent === undefined ? 'w-full animate-pulse opacity-50' : ''}`}
                    style={percent === undefined ? undefined : { width: `${percent}%` }}
                />
            </div>
            <p role="status" className="text-sm text-neutral-500 tabular-nums dark:text-neutral-400">
                {label}
            </p>
            {changing && (
                <p className="text-sm text-neutral-500 dark:text-neutral-400">
                    {kind === 'apple_photos'
                        ? 'This can take several minutes. If macOS asks whether BurstHunter may control Photos, allow it.'
                        : 'This waits for any scan that is already running.'}
                </p>
            )}
        </div>
    );
}
