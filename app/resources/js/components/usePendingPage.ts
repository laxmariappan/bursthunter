import { router } from '@inertiajs/react';
import { useEffect, useState } from 'react';

/** Quicker visits get no skeleton, which would only flash. */
const SLOW_MS = 150;

/** A visit to a page, as opposed to a form being sent or a reload in the background. */
export function isPageVisit(visit: { method: string; async: boolean; prefetch: boolean }): boolean {
    return visit.method === 'get' && !visit.async && !visit.prefetch;
}

/** The path of the page on its way, once it takes long enough to be worth a skeleton. */
export function usePendingPage(): string | null {
    const [pending, setPending] = useState<string | null>(null);

    useEffect(() => {
        let timer: number | undefined;

        const stopStart = router.on('start', ({ detail: { visit } }) => {
            if (!isPageVisit(visit)) return;
            window.clearTimeout(timer);
            timer = window.setTimeout(() => setPending(visit.url.pathname), SLOW_MS);
        });
        const stopFinish = router.on('finish', ({ detail: { visit } }) => {
            if (!isPageVisit(visit)) return;
            window.clearTimeout(timer);
            setPending(null);
        });

        return () => {
            window.clearTimeout(timer);
            stopStart();
            stopFinish();
        };
    }, []);

    return pending;
}

export function isReviewPath(path: string): boolean {
    return path.endsWith('/review');
}
