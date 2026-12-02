import { Link } from '@inertiajs/react';
import BatchActions, { ForgetBatch } from '@/components/BatchActions';
import BatchResult from '@/components/BatchResult';
import GroupingSettings from '@/components/GroupingSettings';
import LibraryProblem from '@/components/LibraryProblem';
import ProgressBar from '@/components/ProgressBar';
import ScanButton from '@/components/ScanButton';
import { alert, panel, primaryButton } from '@/components/styles';
import { isBusy, useLibraryProgress } from '@/components/useLibraryProgress';
import { formatBytes, formatCount, plural } from '@/lib/format';
import type { Library, LibraryProgress, LibraryStats } from '@/types';

export default function LibraryCard({ library }: { library: Library }) {
    const { progress, offline } = useLibraryProgress(library);
    const busy = isBusy(progress.status);
    const { stats } = library;
    const deniedAccess = progress.status === 'error' && progress.error_kind === 'permission_denied';

    return (
        <article className={`${panel} flex flex-col gap-4`}>
            <header className="flex flex-col gap-1">
                <div className="flex flex-wrap items-center gap-2">
                    <h3 className="text-lg font-semibold break-all">{library.name}</h3>
                    <span className="rounded-full bg-neutral-100 px-2 py-0.5 text-xs text-neutral-600 dark:bg-white/10 dark:text-neutral-300">
                        {library.kind === 'folder' ? 'Folder' : 'Apple Photos'}
                    </span>
                </div>
                <p className="font-mono text-xs break-all text-neutral-500 dark:text-neutral-400">{library.path}</p>
            </header>

            {(stats.photos > 0 || progress.status === 'ready') && <Stats stats={stats} />}

            {busy && !progress.stalled && <ProgressBar progress={progress} kind={library.kind} />}

            {busy && progress.stalled && (
                <p role="alert" className={alert}>
                    The work on this library seems to have stopped. You can safely start a scan.
                </p>
            )}

            {offline && (
                <p role="status" className="text-sm text-amber-700 dark:text-amber-300">
                    Cannot reach BurstHunter. Still trying…
                </p>
            )}

            <LibraryProblem progress={progress} kind={library.kind} />

            {progress.status === 'idle' && (
                <p className="text-sm text-neutral-500 dark:text-neutral-400">
                    Not scanned yet. Scanning only reads your photos.
                </p>
            )}

            {progress.status === 'ready' && stats.groups === 0 && !library.last_batch && (
                <p className="text-sm text-neutral-500 dark:text-neutral-400">
                    No bursts or duplicates to review. Nice and tidy.
                </p>
            )}

            {!busy && <Notes progress={progress} />}

            {!busy && library.last_batch && <BatchResult batch={library.last_batch} library={library} />}

            <ForgetBatch library={library} progress={progress} />

            <div className="flex flex-wrap items-center gap-2">
                {progress.status === 'ready' && stats.groups > 0 && (
                    <Link href={`/libraries/${library.id}/review`} className={primaryButton}>
                        Review {plural(stats.groups, 'group')}
                    </Link>
                )}
                <BatchActions library={library} progress={progress} />
                {(!busy || progress.stalled) && !deniedAccess && (
                    <ScanButton
                        id={library.id}
                        label={progress.status === 'idle' ? 'Scan' : 'Scan again'}
                        primary={progress.status !== 'ready'}
                    />
                )}
            </div>

            {progress.status === 'error' && stats.rejects_pending > 0 && (
                <p className="text-sm text-neutral-500 dark:text-neutral-400">
                    Scan this library again before applying.
                </p>
            )}

            {!busy && stats.photos > 0 && <GroupingSettings library={library} />}
        </article>
    );
}

function Stats({ stats }: { stats: LibraryStats }) {
    const items = [
        { label: 'Photos', value: formatCount(stats.photos) },
        { label: 'Groups', value: formatCount(stats.groups) },
        { label: 'Rejects pending', value: formatCount(stats.rejects_pending) },
        { label: 'Reclaimable', value: formatBytes(stats.reclaimable_bytes) },
    ];

    return (
        <dl className="grid grid-cols-2 gap-3 sm:grid-cols-4">
            {items.map(({ label, value }) => (
                <div key={label} className="flex flex-col-reverse">
                    <dt className="text-xs text-neutral-500 dark:text-neutral-400">{label}</dt>
                    <dd className="text-2xl font-semibold tabular-nums">{value}</dd>
                </div>
            ))}
        </dl>
    );
}

/** What the last scan left out. */
function Notes({ progress }: { progress: LibraryProgress }) {
    const {
        not_downloaded_count: remote,
        unsupported_count: unsupported,
        hidden_count: hidden,
        problem_count: problems,
    } = progress;
    const notes = [
        remote > 0 && `${plural(remote, 'photo')} not downloaded from iCloud, so not checked.`,
        unsupported > 0 && `${plural(unsupported, 'photo')} in an unsupported format, so skipped.`,
        hidden > 0 && `${plural(hidden, 'hidden photo')} left alone.`,
        problems > 0 && `${plural(problems, 'item')} could not be read.`,
    ].filter((note) => note !== false);

    if (notes.length === 0) return null;

    return (
        <ul className="flex flex-col gap-1 text-sm text-neutral-500 dark:text-neutral-400">
            {notes.map((note) => (
                <li key={note}>{note}</li>
            ))}
        </ul>
    );
}
