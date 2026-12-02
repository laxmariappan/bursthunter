import { router } from '@inertiajs/react';

/** `focus` and `visibilitychange` come together: ask only once. */
const SETTLE_MS = 50;

/**
 * Reloads the props when the page on screen may be behind the server: it was brought back from history, or its tab
 * has been away while another one made changes. Call before the app is created, to hear of its first page.
 */
export function keepPropsFresh() {
    const [entry] = performance.getEntriesByType('navigation') as PerformanceNavigationTiming[];
    let restored = entry?.type === 'back_forward';
    let sending = false;
    let wanted = false;
    let timer: number | undefined;

    function refresh() {
        window.clearTimeout(timer);
        timer = window.setTimeout(() => {
            if (document.visibilityState === 'hidden') return;
            // Not beside a request being sent: an older answer could land on top of its newer one.
            wanted = sending;
            if (sending) return;
            router.reload({ preserveErrors: true, onNetworkError: () => false, onHttpException: () => false });
        }, SETTLE_MS);
    }

    router.on('start', ({ detail: { visit } }) => {
        if (!visit.async) sending = true;
    });
    router.on('finish', ({ detail: { visit } }) => {
        if (visit.async) return;
        sending = false;
        if (wanted) refresh();
    });
    // Inertia restores the props from history without asking the server, and then says it has navigated.
    window.addEventListener('popstate', () => {
        restored = true;
    });
    router.on('navigate', () => {
        if (!restored) return;
        restored = false;
        refresh();
    });
    window.addEventListener('pageshow', (event) => {
        if (event.persisted) refresh();
    });
    window.addEventListener('focus', refresh);
    document.addEventListener('visibilitychange', refresh);
}
