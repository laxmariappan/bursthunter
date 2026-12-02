/** A burst of frames, with the best one in front. `public/favicon.svg` draws the same mark. */
export default function Logo({ className = 'size-8' }: { className?: string }) {
    return (
        <svg viewBox="0 0 32 32" aria-hidden="true" className={`shrink-0 ${className}`} fill="none">
            <rect
                x="2"
                y="2"
                width="19"
                height="19"
                rx="5"
                strokeWidth="2"
                className="stroke-neutral-300 dark:stroke-neutral-700"
            />
            <rect
                x="6.5"
                y="6.5"
                width="19"
                height="19"
                rx="5"
                strokeWidth="2"
                className="fill-white stroke-neutral-400 dark:fill-neutral-950 dark:stroke-neutral-500"
            />
            <rect x="11" y="11" width="20" height="20" rx="5.5" className="fill-sky-500" />
            <path d="m21 15 1.7 4.3L27 21l-4.3 1.7L21 27l-1.7-4.3L15 21l4.3-1.7z" className="fill-white" />
        </svg>
    );
}
