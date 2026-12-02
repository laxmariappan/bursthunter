import { AutomationHelp, OpenLibraryWarning } from '@/components/PermissionHelp';
import { alert } from '@/components/styles';
import { formatBytes, formatCount, plural } from '@/lib/format';
import type { Batch, BatchError, Library, LibraryKind } from '@/types';

interface Advice {
    title: string;
    next?: string;
    /** Photos may well have another library open. */
    checkOpenLibrary?: boolean;
}

const advice: Record<Exclude<BatchError, 'not_authorized'>, Advice> = {
    interrupted: { title: 'Apply was interrupted', next: 'Nothing was deleted.' },
    cancelled: { title: 'Apply did not start' },
    files_failed: { title: 'Some photos were left as they were', next: 'Nothing was deleted.' },
    conflicts: {
        title: 'Undo is waiting for you',
        next: 'Nothing is ever overwritten. The files in the way are listed below.',
    },
    library_not_found: {
        title: 'Library not found',
        next: 'Connect the drive or put the folder back, then try again.',
    },
    not_responding: {
        title: 'Photos did not respond',
        next: 'Open Photos, close any question it is asking, then try again.',
        checkOpenLibrary: true,
    },
    nothing_found: { title: 'Is another library open in Photos?', checkOpenLibrary: true },
    partly_found: { title: 'Photos did not know some of these photos', checkOpenLibrary: true },
    albums_gone: {
        title: 'The albums were not found',
        next: 'BurstHunter keeps this batch, so you can undo again.',
        checkOpenLibrary: true,
    },
    failed: { title: 'That did not work', next: 'Try again. The BurstHunter log has the details.' },
};

/** What the last apply, or its undo, did. */
export default function BatchResult({ batch, library }: { batch: Batch; library: Library }) {
    const { kind, path } = library;
    const skipped = batch.groups_skipped;

    return (
        <section aria-label="Last apply" className="flex flex-col gap-3 text-sm">
            <Headline batch={batch} kind={kind} />

            {batch.status !== 'undone' && skipped > 0 && (
                <p className="text-neutral-500 dark:text-neutral-400">
                    {plural(skipped, 'group')} skipped and left alone, so that no group loses every photo.
                </p>
            )}

            {batch.error_kind === 'not_authorized' && <AutomationHelp path={path} />}

            {batch.error_kind !== null && batch.error_kind !== 'not_authorized' && (
                <Trouble message={batch.error} path={path} {...advice[batch.error_kind]} />
            )}

            {/* A message without a kind is only a notice. */}
            {batch.error_kind === null && batch.error && <p role="status">{batch.error}</p>}

            <Problems batch={batch} kind={kind} />
        </section>
    );
}

function Trouble({ title, next, checkOpenLibrary, message, path }: Advice & { message: string | null; path: string }) {
    return (
        <div role="alert" className={`${alert} flex flex-col gap-1`}>
            <p className="font-medium">{title}</p>
            {message && <p className="break-words">{message}</p>}
            {next && <p>{next}</p>}
            {checkOpenLibrary && <OpenLibraryWarning path={path} />}
        </div>
    );
}

function Headline({ batch, kind }: { batch: Batch; kind: LibraryKind }) {
    const { status, files_moved: count, bytes_moved: bytes, albums } = batch;
    const photos = `${plural(count, 'photo')} (${formatBytes(bytes)})`;
    const strong = 'text-base font-medium';

    if (status === 'undone') {
        return (
            <p role="status" className={strong}>
                {kind === 'folder'
                    ? 'Undone. Everything still in the review folder is back where it was.'
                    : 'Undone. BurstHunter removed its albums. No photo was touched.'}
            </p>
        );
    }

    // Not busy, yet still applying: cut short, and the library could not be looked at.
    if (status === 'applying') {
        return <p className={strong}>The last apply did not finish.</p>;
    }

    if (kind === 'folder') {
        return (
            <p role="status" className={strong}>
                {count > 0 ? `Moved ${photos} to _bursthunter_review.` : 'No photos were moved.'} Nothing was deleted.
            </p>
        );
    }

    const review = albums.find((name) => name.startsWith('BurstHunter – Review'));

    if (count > 0 && review) {
        return (
            <div role="status" className="flex flex-col gap-1">
                <p className={strong}>Added to album, delete them in Photos.</p>
                <p>
                    {photos} {count === 1 ? 'is' : 'are'} in “{review}”. BurstHunter moved and deleted nothing.
                </p>
                <Albums names={albums.filter((name) => name !== review)} label="Also made" />
            </div>
        );
    }

    return (
        <div role="status" className="flex flex-col gap-1">
            <p className={strong}>
                {albums.length > 0 ? 'No photo was moved or deleted.' : 'Nothing was added to an album.'}
            </p>
            <Albums names={albums} label="BurstHunter albums in Photos" />
        </div>
    );
}

function Albums({ names, label }: { names: string[]; label: string }) {
    if (names.length === 0) return null;

    return (
        <p className="text-neutral-500 dark:text-neutral-400">
            {label}: {names.map((name) => `“${name}”`).join(', ')}
        </p>
    );
}

function Problems({ batch, kind }: { batch: Batch; kind: LibraryKind }) {
    const { problems, files_failed: failed, error_kind: error } = batch;
    if (failed === 0 && problems.length === 0) return null;

    const total = Math.max(failed, problems.length);
    const conflicts = error === 'conflicts';
    let title = `${plural(total, 'photo')} not ${kind === 'folder' ? 'moved' : 'added'}`;
    if (conflicts) title = `${plural(total, 'file')} in the way`;

    if (problems.length === 0) {
        return <p className="text-neutral-500 dark:text-neutral-400">{title}.</p>;
    }

    return (
        <details open={conflicts}>
            <summary className="cursor-pointer font-medium select-none">{title}</summary>
            <ul className="mt-2 flex max-h-64 flex-col gap-2 overflow-y-auto rounded-xl border border-neutral-200 p-3 dark:border-white/10">
                {problems.map((problem, index) => (
                    <li key={`${index}-${problem.path}`}>
                        <p className="font-mono text-xs break-all">{problem.path}</p>
                        <p className="break-words text-neutral-500 dark:text-neutral-400">{problem.reason}</p>
                    </li>
                ))}
            </ul>
            {total > problems.length && (
                <p className="mt-1 text-neutral-500 dark:text-neutral-400">
                    Showing {formatCount(problems.length)} of {formatCount(total)}.
                </p>
            )}
        </details>
    );
}
