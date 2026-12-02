import '../css/app.css';
import { createInertiaApp, router } from '@inertiajs/react';
import { keepPropsFresh } from '@/lib/freshness';

if (typeof window !== 'undefined') keepPropsFresh();

void createInertiaApp({
    serverHead: true,
    progress: {
        color: '#0ea5e9',
    },
});

if (import.meta.env.DEV && typeof document !== 'undefined') {
    document.addEventListener('laravel:restarted', (event) => {
        event.preventDefault();
        router.reload();
    });
}
