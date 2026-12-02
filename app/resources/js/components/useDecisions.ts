import { router } from '@inertiajs/react';
import { useEffect, useEffectEvent, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { isPageVisit } from '@/components/usePendingPage';
import type { ReviewGroup, ReviewPhoto, ReviewProps } from '@/types';

type Choice = 'keep' | 'reject';

/** A decision that the server has not confirmed yet. */
interface Change {
    url: string;
    data: Record<string, string | number>;
    choices: ReadonlyMap<number, Choice>;
}

const NOT_SAVED = 'A change could not be confirmed as saved.';
const UNCHECKED =
    'This page may not show what is saved: check that BurstHunter is running. Apply waits until it answers.';
const CHECKED = 'The photos now show what is saved.';
const RETRY_MS = 2000;

function apply(groups: ReviewGroup[], changes: Change[]): ReviewGroup[] {
    if (changes.length === 0) return groups;

    return groups.map((group) => ({
        ...group,
        photos: group.photos.map((photo) =>
            changes.reduce<ReviewPhoto>((shown, change) => {
                const decision = change.choices.get(shown.id);
                return decision ? { ...shown, decision } : shown;
            }, photo),
        ),
    }));
}

function only(group: ReviewGroup, keeper: number): Change {
    return {
        url: `/groups/${group.id}/decision`,
        data: { action: 'reject_others', keeper_id: keeper },
        choices: new Map(group.photos.map((photo) => [photo.id, photo.id === keeper ? 'keep' : 'reject'])),
    };
}

/**
 * Decisions show at once and are sent one at a time, in the order they were made: a second Inertia visit would
 * cancel the first. Until the server confirms them they are laid over the page props. If one fails, it and all
 * that were made after it are dropped. It may have been saved all the same, so the page counts as unconfirmed
 * until the props have been loaded again.
 */
export function useDecisions(groups: ReviewGroup[]) {
    const server = useRef(groups);
    const queue = useRef<Change[]>([]);
    const sending = useRef(false);
    const visiting = useRef(false);
    const then = useRef<(() => void) | null>(null);
    const [pending, setPending] = useState<Change[]>([]);
    /** What went wrong with the last change that failed. Stays until dismissed. */
    const [failure, setFailure] = useState<string | null>(null);
    /** Advice about the last key, gone with the next one. */
    const [hint, setHint] = useState<string | null>(null);
    const [unconfirmed, setUnconfirmed] = useState(false);

    useLayoutEffect(() => {
        server.current = groups;
    }, [groups]);

    const shown = useMemo(() => apply(groups, pending), [groups, pending]);

    function recheck() {
        // A change or page on its way would cancel this, or be cancelled by it.
        if (sending.current || visiting.current) return;

        router.reload({
            only: ['library', 'groups'],
            onSuccess: () => setUnconfirmed(false),
            onHttpException: () => false,
            onNetworkError: () => false,
        });
    }

    const retry = useEffectEvent(recheck);

    useEffect(() => {
        if (!unconfirmed) return;
        const timer = window.setInterval(() => retry(), RETRY_MS);
        return () => window.clearInterval(timer);
    }, [unconfirmed]);

    function send() {
        if (sending.current || visiting.current) return;

        const change = queue.current[0];
        if (!change) {
            const next = then.current;
            then.current = null;
            next?.();
            return;
        }

        sending.current = true;
        let outcome: 'saved' | 'failed' | 'cancelled' = 'failed';
        let problem = NOT_SAVED;

        router.post(change.url, change.data, {
            preserveScroll: true,
            preserveState: true,
            showProgress: false,
            onSuccess: (page) => {
                outcome = 'saved';
                setUnconfirmed(false);
                // Ahead of React, so that the next key press already sees what was saved.
                const { groups: saved } = page.props as unknown as Partial<ReviewProps>;
                if (saved) server.current = saved.data;
            },
            onError: (errors) => {
                problem = Object.values(errors)[0] ?? NOT_SAVED;
            },
            onCancel: () => {
                outcome = 'cancelled';
            },
            onHttpException: () => false,
            onNetworkError: () => false,
            onFinish: () => {
                sending.current = false;
                if (outcome === 'saved') queue.current = queue.current.slice(1);
                if (outcome === 'failed') {
                    queue.current = [];
                    then.current = null;
                    setFailure(`${problem} Any changes made after it were dropped.`);
                    setUnconfirmed(true);
                    recheck();
                }
                setPending(queue.current);
                // A cancelled change is sent again: sending one twice does no harm.
                window.setTimeout(send, 0);
            },
        });
    }

    const visitEnded = useEffectEvent(() => {
        visiting.current = false;
        send();
    });

    // A decision sent during a page visit would cancel it.
    useEffect(() => {
        const stopStart = router.on('start', (event) => {
            if (isPageVisit(event.detail.visit)) visiting.current = true;
        });
        const stopFinish = router.on('finish', (event) => {
            if (isPageVisit(event.detail.visit)) visitEnded();
        });

        return () => {
            stopStart();
            stopFinish();
        };
    }, []);

    function add(change: Change) {
        setHint(null);
        queue.current = [...queue.current, change];
        setPending(queue.current);
        send();
    }

    /** The group as it will be once everything queued is saved. */
    function find(groupId: number): ReviewGroup | undefined {
        return apply(server.current, queue.current).find((group) => group.id === groupId);
    }

    return {
        groups: shown,
        saving: pending.length > 0,
        /** A change failed, and the props have not been loaded since. */
        unconfirmed,
        error: failure === null ? hint : `${failure} ${unconfirmed ? UNCHECKED : CHECKED}`,
        dismiss: () => {
            setFailure(null);
            setHint(null);
        },

        toggle(groupId: number, photoId: number) {
            const photo = find(groupId)?.photos.find((candidate) => candidate.id === photoId);
            if (!photo) return;
            const decision: Choice = photo.decision === 'reject' ? 'keep' : 'reject';
            add({ url: `/photos/${photoId}/decision`, data: { decision }, choices: new Map([[photoId, decision]]) });
        },

        keepAll(groupId: number) {
            const group = find(groupId);
            if (!group) return;
            add({
                url: `/groups/${groupId}/decision`,
                data: { action: 'keep_all' },
                choices: new Map(group.photos.map((photo) => [photo.id, 'keep'])),
            });
        },

        /** Keys 1 to 9: `position` counts from 1. */
        pick(groupId: number, position: number) {
            const group = find(groupId);
            const photo = group?.photos[position - 1];
            if (group && photo) add(only(group, photo.id));
        },

        /** The keeper is the only photo marked to keep, or else the best shot, as on the server. */
        rejectOthers(groupId: number) {
            const group = find(groupId);
            if (!group) return;
            const kept = group.photos.filter((photo) => photo.decision === 'keep');
            const keeper = kept.length === 1 ? kept[0] : group.photos.find((photo) => photo.is_best);
            if (keeper) add(only(group, keeper.id));
            else setHint('Choose the photo to keep with the keys 1 to 9.');
        },

        /** Runs `next` when nothing is left to save; never, if saving fails. */
        afterSaved(next: () => void) {
            then.current = next;
            send();
        },
        /** Whether another page is on its way. */
        isLeaving: () => then.current !== null || visiting.current,
        isSaving: () => queue.current.length > 0,
    };
}
