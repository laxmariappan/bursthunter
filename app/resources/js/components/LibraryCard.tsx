import { Form, Link } from '@inertiajs/react';
import GroupingSettings from '@/components/GroupingSettings';
import { alert, panel, primaryButton, secondaryButton } from '@/components/styles';
import { isBusy, useLibraryProgress } from '@/components/useLibraryProgress';
import { formatBytes, formatCount, plural } from '@/lib/format';
import type { Library, LibraryError, LibraryKind, LibraryProgress, LibraryStats } from '@/types';

const errorTitles: Record<LibraryError, string> = {
    permission_denied: 'Permission needed',
    not_found: 'Library not found',
    unsupported: 'This library cannot be scanned',
    busy: 'The library was busy',
    failed: 'The scan did not finish',
};

export default function LibraryCard({ library }: { library: Library }) {
    const { progress, offline } = useLibraryProgress(library);
    const busy = isBusy(progress.status);
    const { stats } = library;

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

            {busy && !progress.stalled && <ProgressBar progress={progress} />}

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

            {progress.status === 'error' && (
                <div role="alert" className={`${alert} flex flex-col gap-1`}>
                    <p className="font-medium">{errorTitles[progress.error_kind ?? 'failed']}</p>
                    <p>{progress.error}</p>
                </div>
            )}

            {progress.status === 'idle' && (
                <p className="text-sm text-neutral-500 dark:text-neutral-400">
                    Not scanned yet. Scanning only reads your photos.
                </p>
            )}

            {progress.status === 'ready' && stats.groups === 0 && (
                <p className="text-sm text-neutral-500 dark:text-neutral-400">
                    No bursts or duplicates to review. Nice and tidy.
                </p>
            )}

            {!busy && <Notes progress={progress} />}

            {!busy && library.can_forget_batch && library.undo_batch && (
                <ForgetBatch id={library.undo_batch.id} kind={library.kind} />
            )}

            {(!busy || progress.stalled) && (
                <div className="flex flex-wrap items-center gap-2">
                    {progress.status === 'ready' && stats.groups > 0 && (
                        <Link href={`/libraries/${library.id}/review`} className={primaryButton}>
                            Review {plural(stats.groups, 'group')}
                        </Link>
                    )}
                    <ScanButton id={library.id} progress={progress} />
                </div>
            )}

            {!busy && stats.photos > 0 && <GroupingSettings library={library} />}
        </article>
    );
}

function ScanButton({ id, progress }: { id: number; progress: LibraryProgress }) {
    let label = 'Scan again';
    if (progress.status === 'idle') label = 'Scan';
    if (progress.error_kind === 'permission_denied') label = 'Retry';

    return (
        <Form action={`/libraries/${id}/scan`} method="post" options={{ preserveScroll: true }}>
            {({ processing }) => (
                <button
                    type="submit"
                    disabled={processing}
                    className={progress.status === 'ready' ? secondaryButton : primaryButton}
                >
                    {processing ? 'Starting…' : label}
                </button>
            )}
        </Form>
    );
}

const lostBatch: Record<LibraryKind, { notice: string; confirm: string }> = {
    folder: {
        notice: 'The review folder of the last apply is gone, so that apply cannot be undone.',
        confirm:
            'Forget this batch?\n\nIt can then never be undone from BurstHunter, and the library is scanned again. No file is changed or deleted.\n\nIf you only moved the review folder, cancel and put it back.',
    },
    apple_photos: {
        notice: 'The last undo did not find its albums in Photos.',
        confirm:
            'Forget this batch?\n\nOnly do this if you deleted the albums yourself. If Photos had another library open, cancel, open this one and undo again.\n\nNo photo or album is changed, and the library is scanned again.',
    },
};

/** For a batch that can no longer be undone: until it goes, earlier ones cannot be undone either. */
function ForgetBatch({ id, kind }: { id: number; kind: LibraryKind }) {
    const { notice, confirm } = lostBatch[kind];

    return (
        <Form
            action={`/batches/${id}`}
            method="delete"
            options={{ preserveScroll: true }}
            onBefore={() => window.confirm(confirm)}
            className={`${alert} flex flex-col items-start gap-2`}
        >
            {({ processing, errors }) => (
                <>
                    <p>{notice}</p>
                    <button type="submit" disabled={processing} className={secondaryButton}>
                        {processing ? 'Forgetting…' : 'Forget this batch'}
                    </button>
                    {errors.forget && <p role="alert">{errors.forget}</p>}
                </>
            )}
        </Form>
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

function ProgressBar({ progress }: { progress: LibraryProgress }) {
    const { status, progress_done: done, progress_total: total } = progress;
    const counted = status === 'scanning' && total > 0;
    const percent = counted ? Math.min(100, Math.round((done / total) * 100)) : undefined;

    let label = 'Looking for new photos…';
    if (status === 'grouping') label = 'Grouping similar shots…';
    if (status === 'applying') label = 'Applying your rejects…';
    if (status === 'undoing') label = 'Undoing the last apply…';
    if (counted) label = `Analysing ${formatCount(done)} of ${plural(total, 'new or changed photo')}`;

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
            <p className="text-sm text-neutral-500 tabular-nums dark:text-neutral-400">{label}</p>
        </div>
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
