import { Form } from '@inertiajs/react';
import ConfirmAction from '@/components/ConfirmAction';
import { OpenLibraryWarning } from '@/components/PermissionHelp';
import { alert, secondaryButton } from '@/components/styles';
import { isBusy } from '@/components/useLibraryProgress';
import { formatBytes, plural } from '@/lib/format';
import type { Batch, Library, LibraryKind, LibraryProgress } from '@/types';

const dates = new Intl.DateTimeFormat('en-US', { dateStyle: 'medium', timeStyle: 'short' });

interface Props {
    library: Library;
    progress: LibraryProgress;
    /** Decisions are on their way or unconfirmed, so what the page shows may be behind. */
    behind?: boolean;
}

/** Apply (PRD F9, P5) and Undo (F10, P6). Renders buttons, for a row of them. */
export default function BatchActions({ library, progress, behind = false }: Props) {
    const busy = isBusy(progress.status);

    return (
        <>
            <ApplyButton library={library} disabled={behind || progress.status !== 'ready'} />
            {/* Lost work can be taken over by an undo, but not by a new apply. */}
            {library.undo_batch && (
                <UndoButton
                    batch={library.undo_batch}
                    library={library}
                    disabled={behind || (busy && !progress.stalled)}
                />
            )}
        </>
    );
}

function ApplyButton({ library, disabled }: { library: Library; disabled: boolean }) {
    const { stats, kind, path } = library;
    const folder = kind === 'folder';
    const skipping = stats.groups_all_rejected;
    // Which of the rejects belong to skipped groups is not known here, so the totals are a ceiling.
    const upTo = skipping > 0 ? 'Up to ' : '';
    const photos = `${plural(stats.rejects_pending, 'photo')} (${formatBytes(stats.reclaimable_bytes)})`;

    return (
        <ConfirmAction
            action={`/libraries/${library.id}/apply`}
            errorKey="apply"
            label={`Apply ${plural(stats.rejects_pending, 'reject')}…`}
            title={folder ? 'Move your rejects to the review folder?' : 'Add your rejects to a Photos album?'}
            confirm={folder ? 'Move to review folder' : 'Add to album'}
            disabled={disabled}
            primary
            // Not unmounted: an open dialog has to say why there is nothing left to confirm.
            empty={stats.rejects_pending === 0}
            shown={{ name: 'rejects_fingerprint', value: stats.rejects_fingerprint }}
        >
            {folder ? (
                <>
                    <p>
                        <strong>
                            {upTo}
                            {photos}
                        </strong>{' '}
                        will be moved to <span className="font-mono">_bursthunter_review</span> inside this library.
                    </p>
                    <p>Nothing is deleted and no photo is changed. You can undo this.</p>
                </>
            ) : (
                <>
                    <p>
                        <strong>
                            {upTo}
                            {photos}
                        </strong>{' '}
                        will be added to a new album, “BurstHunter – Review” with today’s date. The photos you keep go
                        into a “BurstHunter – Best” album.
                    </p>
                    <p>
                        Albums only: no photo is moved or deleted. To free space, delete the rejects in Photos yourself.
                    </p>
                    <p>The first time, macOS asks whether BurstHunter may control Photos. Allow it.</p>
                    <div className={alert}>
                        <OpenLibraryWarning path={path} />
                    </div>
                </>
            )}
            {skipping > 0 && (
                <p className={alert}>
                    {plural(skipping, 'group')} {skipping === 1 ? 'has' : 'have'} every photo rejected and will be
                    skipped. Keep at least one photo in a group to include it.
                </p>
            )}
            <p className="text-neutral-500 dark:text-neutral-400">This covers the whole library.</p>
        </ConfirmAction>
    );
}

function UndoButton({ batch, library, disabled }: { batch: Batch; library: Library; disabled: boolean }) {
    const folder = library.kind === 'folder';

    return (
        <ConfirmAction
            action={`/batches/${batch.id}/undo`}
            errorKey="undo"
            label={folder ? 'Undo last apply…' : 'Undo: remove albums…'}
            title={folder ? 'Put the photos back?' : 'Remove BurstHunter’s albums?'}
            confirm={folder ? 'Put them back' : 'Remove albums'}
            disabled={disabled}
        >
            <p>
                This takes back the apply of {dates.format(new Date(batch.created_at))}
                {batch.files_moved > 0 && ` (${plural(batch.files_moved, 'photo')})`}.
            </p>
            {folder ? (
                <p>
                    Photos move from <span className="font-mono">_bursthunter_review</span> back to where they were.
                    Nothing is overwritten: if a file is in the way, nothing moves and you see the list.
                </p>
            ) : (
                <>
                    <p>Only the albums BurstHunter made are removed. Your photos are never touched.</p>
                    {batch.albums.length > 0 && <p>{batch.albums.map((name) => `“${name}”`).join(', ')}</p>}
                    <div className={alert}>
                        <OpenLibraryWarning path={library.path} />
                    </div>
                </>
            )}
        </ConfirmAction>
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
export function ForgetBatch({ library, progress }: { library: Library; progress: LibraryProgress }) {
    if (!library.can_forget_batch || !library.undo_batch || isBusy(progress.status)) return null;

    const { notice, confirm } = lostBatch[library.kind];

    return (
        <Form
            action={`/batches/${library.undo_batch.id}`}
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
