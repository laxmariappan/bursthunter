import { Link, router, usePage } from '@inertiajs/react';
import { useEffect, useEffectEvent, useRef, useState } from 'react';
import BatchActions, { ForgetBatch } from '@/components/BatchActions';
import BatchResult from '@/components/BatchResult';
import GroupCard from '@/components/GroupCard';
import LibraryProblem from '@/components/LibraryProblem';
import Lightbox from '@/components/Lightbox';
import ProgressBar from '@/components/ProgressBar';
import ScanButton from '@/components/ScanButton';
import { alert, secondaryButton } from '@/components/styles';
import { useDecisions } from '@/components/useDecisions';
import { isBusy, useLibraryProgress } from '@/components/useLibraryProgress';
import { formatBytes, formatCount, plural } from '@/lib/format';
import type { ReviewPhoto, ReviewProps } from '@/types';

const REVIEW_PROPS = ['library', 'groups'];

const shortcuts = [
    { keys: ['←', '→'], label: 'groups' },
    { keys: ['1-9'], label: 'pick' },
    { keys: ['k'], label: 'keep all' },
    { keys: ['x'], label: 'reject others' },
    { keys: ['Enter'], label: 'next' },
];

export default function Review({ library, groups }: ReviewProps) {
    const decisions = useDecisions(groups.data);
    const { progress, offline } = useLibraryProgress(library, REVIEW_PROPS);
    const busy = isBusy(progress.status);
    // The server refuses decisions while an apply or undo has the library.
    const locked = progress.status === 'applying' || progress.status === 'undoing';
    const { toast } = usePage().flash;
    const { status } = usePage().props;

    const [active, setActive] = useState(0);
    const [viewing, setViewing] = useState<ReviewPhoto | null>(null);
    const [edge, setEdge] = useState<string | null>(null);
    // Key presses can come faster than renders.
    const current = useRef(0);
    const scroll = useRef(false);

    const index = Math.max(0, Math.min(active, decisions.groups.length - 1));

    function activate(next: number) {
        current.current = next;
        setActive(next);
        setEdge(null);
    }

    useEffect(() => {
        if (!scroll.current) return;
        scroll.current = false;
        document.querySelector('[aria-current="true"]')?.scrollIntoView({ block: 'start' });
    }, [index, groups.current_page]);

    /** Waits for the decisions to be saved: a visit would cancel the one being sent. */
    function turn(url: string, toEnd: boolean) {
        decisions.afterSaved(() =>
            router.visit(url, {
                preserveState: true,
                onSuccess: (page) => {
                    const next = (page.props as unknown as ReviewProps).groups.data;
                    scroll.current = toEnd;
                    activate(toEnd ? Math.max(0, next.length - 1) : 0);
                },
            }),
        );
    }

    function move(step: 1 | -1) {
        const next = current.current + step;
        if (next >= 0 && next < groups.data.length) {
            scroll.current = true;
            activate(next);
            return;
        }
        const url = step > 0 ? groups.next_page_url : groups.prev_page_url;
        if (url) turn(url, step < 0);
        else setEdge(step > 0 ? 'That was the last group. Nice work.' : 'This is the first group.');
    }

    const onKey = useEffectEvent((event: KeyboardEvent) => {
        if (event.defaultPrevented || event.isComposing) return;
        if (event.metaKey || event.ctrlKey || event.altKey || event.shiftKey) return;

        const target = event.target instanceof Element ? event.target : null;
        if (target?.closest('input, textarea, select, [contenteditable]:not([contenteditable="false"])')) return;
        if (document.querySelector('dialog[open]')) return;
        // On a focused link or button `Enter` keeps its usual meaning; on a photo it means "next group".
        if (event.key === 'Enter' && target?.closest('a, button:not([data-thumb])')) return;

        if (decisions.isLeaving()) return;

        // A reload may have left fewer groups than there were.
        current.current = Math.max(0, Math.min(current.current, groups.data.length - 1));
        const group = groups.data[current.current];
        if (!group) return;

        if (event.key === 'ArrowLeft') move(-1);
        else if (event.key === 'ArrowRight' || event.key === 'Enter') move(1);
        else if (event.repeat || locked) return;
        else if (/^[1-9]$/.test(event.key)) decisions.pick(group.id, Number(event.key));
        else if (event.key === 'k') decisions.keepAll(group.id);
        else if (event.key === 'x') decisions.rejectOthers(group.id);
        else return;

        event.preventDefault();
    });

    useEffect(() => {
        const listener = (event: KeyboardEvent) => onKey(event);
        window.addEventListener('keydown', listener);
        return () => window.removeEventListener('keydown', listener);
    }, []);

    /** For links: leaves only once the decisions are saved. */
    const whenSaved = (url: string) => () => {
        if (!decisions.isSaving()) return true;
        decisions.afterSaved(() => router.visit(url));
        return false;
    };

    const { stats } = library;
    // `status` is the notice after an expired page.
    const notice = [toast, status].find((message) => typeof message === 'string');

    return (
        <>
            <main className="mx-auto flex max-w-6xl flex-col gap-6 px-5 pt-8 pb-44">
                <header className="flex flex-col gap-2">
                    <Link
                        href="/"
                        onBefore={whenSaved('/')}
                        className="self-start text-sm text-neutral-500 hover:underline dark:text-neutral-400"
                    >
                        ← Libraries
                    </Link>
                    <h1 className="text-2xl font-semibold tracking-tight break-all">{library.name}</h1>
                    <p className="text-sm text-neutral-500 tabular-nums dark:text-neutral-400">
                        {plural(stats.groups, 'group')} · {plural(stats.rejects_pending, 'reject')} pending ·{' '}
                        {formatBytes(stats.reclaimable_bytes)} reclaimable
                    </p>
                </header>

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

                {!busy && library.last_batch && <BatchResult batch={library.last_batch} library={library} />}

                <ForgetBatch library={library} progress={progress} />

                <div className="flex flex-wrap items-center gap-2 empty:hidden">
                    <BatchActions library={library} progress={progress} saving={decisions.saving} />
                    {(progress.stalled ||
                        (progress.status === 'error' && progress.error_kind !== 'permission_denied')) && (
                        <ScanButton id={library.id} label="Scan again" />
                    )}
                </div>

                {notice && (
                    <p role="status" className={alert}>
                        {notice}
                    </p>
                )}

                {decisions.groups.length === 0 ? (
                    <div className="flex flex-col items-center gap-4 py-24 text-center">
                        <h2 className="text-xl font-semibold">
                            {groups.total === 0 ? 'Nothing to review' : 'Nothing on this page'}
                        </h2>
                        <p className="text-neutral-500 dark:text-neutral-400">
                            {groups.total > 0 && 'There are fewer groups than there were.'}
                            {groups.total === 0 &&
                                (library.last_batch?.status === 'applied'
                                    ? 'All done here. Nothing else is waiting for review.'
                                    : 'No bursts or duplicates here. You can change the grouping settings on the Libraries page.')}
                        </p>
                        <Link href={groups.total === 0 ? '/' : groups.first_page_url} className={secondaryButton}>
                            {groups.total === 0 ? 'Back to libraries' : 'Go to the first page'}
                        </Link>
                    </div>
                ) : (
                    decisions.groups.map((group, position) => (
                        <GroupCard
                            key={group.id}
                            group={group}
                            active={position === index}
                            locked={locked}
                            onActivate={() => activate(position)}
                            onToggle={(photoId) => decisions.toggle(group.id, photoId)}
                            onKeepAll={() => decisions.keepAll(group.id)}
                            onRejectOthers={() => decisions.rejectOthers(group.id)}
                            onOpen={setViewing}
                        />
                    ))
                )}

                {groups.last_page > 1 && decisions.groups.length > 0 && (
                    <nav aria-label="Pages" className="flex items-center justify-between gap-3">
                        <PageLink url={groups.prev_page_url} label="Previous page" whenSaved={whenSaved} />
                        <p className="text-sm text-neutral-500 tabular-nums dark:text-neutral-400">
                            Page {formatCount(groups.current_page)} of {formatCount(groups.last_page)}
                        </p>
                        <PageLink url={groups.next_page_url} label="Next page" whenSaved={whenSaved} />
                    </nav>
                )}
            </main>

            <footer className="fixed inset-x-0 bottom-0 flex flex-col items-center gap-2 border-t border-neutral-200 bg-white/90 px-4 py-3 backdrop-blur dark:border-white/10 dark:bg-neutral-950/90">
                {decisions.error && (
                    <div role="alert" className={`${alert} flex items-center gap-3 !py-2`}>
                        <p>{decisions.error}</p>
                        <button type="button" onClick={decisions.dismiss} className="font-medium underline">
                            Dismiss
                        </button>
                    </div>
                )}
                <p role="status" className="text-sm text-neutral-500 empty:hidden dark:text-neutral-400">
                    {edge ?? (decisions.saving ? 'Saving…' : '')}
                </p>
                <ul aria-label="Keyboard shortcuts" className="flex flex-wrap justify-center gap-x-6 gap-y-2">
                    {shortcuts.map(({ keys, label }) => (
                        <li key={label} className="flex items-center gap-2">
                            {keys.map((key) => (
                                <kbd
                                    key={key}
                                    className="min-w-9 rounded-lg border border-b-2 border-neutral-300 px-2.5 py-1 text-center font-mono text-base dark:border-white/20"
                                >
                                    {key}
                                </kbd>
                            ))}
                            <span className="text-sm text-neutral-600 dark:text-neutral-300">{label}</span>
                        </li>
                    ))}
                </ul>
            </footer>

            {viewing && <Lightbox key={viewing.id} photo={viewing} onClose={() => setViewing(null)} />}
        </>
    );
}

interface PageLinkProps {
    url: string | null;
    label: string;
    whenSaved: (url: string) => () => boolean;
}

function PageLink({ url, label, whenSaved }: PageLinkProps) {
    if (!url) {
        return (
            <span aria-disabled="true" className={`${secondaryButton} pointer-events-none opacity-40`}>
                {label}
            </span>
        );
    }

    return (
        <Link href={url} onBefore={whenSaved(url)} className={secondaryButton}>
            {label}
        </Link>
    );
}
