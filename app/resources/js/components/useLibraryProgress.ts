import { router } from '@inertiajs/react';
import { useEffect, useState } from 'react';
import type { Library, LibraryProgress, LibraryStatus } from '@/types';

const POLL_MS = 1000;

export function isBusy(status: LibraryStatus): boolean {
    return status === 'scanning' || status === 'grouping' || status === 'applying' || status === 'undoing';
}

const HOME_PROPS = ['libraries'];

function reload(only: string[]): Promise<void> {
    return new Promise((resolve) => router.reload({ only, onFinish: () => resolve() }));
}

/**
 * The library's progress, polled every second while it is busy. When the work ends, the page props named in
 * `only` are reloaded, so that the new status and the new stats appear together. Pass a constant array.
 */
export function useLibraryProgress(
    library: Library,
    only: string[] = HOME_PROPS,
): { progress: LibraryProgress; offline: boolean } {
    const [polled, setPolled] = useState<{ library: Library; progress: LibraryProgress } | null>(null);
    const [offline, setOffline] = useState(false);

    useEffect(() => {
        if (!isBusy(library.status)) return;

        const abort = new AbortController();
        let timer: number | undefined;

        const poll = async () => {
            try {
                const response = await fetch(`/libraries/${library.id}/status`, {
                    headers: { Accept: 'application/json' },
                    signal: abort.signal,
                });
                if (!response.ok) throw new Error(`status ${response.status}`);
                const progress = (await response.json()) as LibraryProgress;
                setOffline(false);
                if (isBusy(progress.status)) {
                    setPolled({ library, progress });
                } else {
                    await reload(only);
                }
            } catch {
                if (!abort.signal.aborted) setOffline(true);
            }
            // New props end this effect; until they arrive, keep asking.
            if (!abort.signal.aborted) schedule();
        };
        const schedule = () => {
            timer = window.setTimeout(() => void poll(), POLL_MS);
        };
        schedule();

        return () => {
            abort.abort();
            window.clearTimeout(timer);
        };
    }, [library, only]);

    return {
        // An earlier poll says nothing about newer props.
        progress: polled?.library === library ? polled.progress : library,
        offline: offline && isBusy(library.status),
    };
}
