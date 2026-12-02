import { panel } from '@/components/styles';

/** A grey shape where something is about to appear. */
export function Shimmer({ className }: { className: string }) {
    // A `span`, so that it may sit inside a button.
    return (
        <span
            aria-hidden="true"
            className={`block bg-neutral-100 motion-safe:animate-pulse dark:bg-white/5 ${className}`}
        />
    );
}

export function GroupSkeletons({ count = 2 }: { count?: number }) {
    return (
        <div role="status" className="flex flex-col gap-6">
            <span className="sr-only">Loading photos…</span>
            {Array.from({ length: count }, (_, group) => (
                <div key={group} className={`${panel} flex flex-col gap-4 !p-4`}>
                    <Shimmer className="h-6 w-48 rounded-full" />
                    <div className="grid grid-cols-2 gap-4 sm:grid-cols-3 lg:grid-cols-5">
                        {Array.from({ length: 5 }, (_, photo) => (
                            <Shimmer key={photo} className="aspect-4/3 rounded-xl" />
                        ))}
                    </div>
                </div>
            ))}
        </div>
    );
}

export function ReviewSkeleton() {
    return (
        <main aria-busy="true" className="mx-auto flex max-w-6xl flex-col gap-6 px-5 pt-8">
            <div className="flex flex-col gap-3">
                <Shimmer className="h-4 w-24 rounded-full" />
                <Shimmer className="h-8 w-56 rounded-lg" />
                <Shimmer className="h-4 w-72 max-w-full rounded-full" />
            </div>
            <GroupSkeletons count={3} />
        </main>
    );
}

export function HomeSkeleton() {
    return (
        <main aria-busy="true" className="mx-auto flex max-w-4xl flex-col gap-10 px-5 py-10 sm:py-16">
            <div role="status" className="flex flex-col gap-3">
                <span className="sr-only">Loading your libraries…</span>
                <Shimmer className="h-10 w-56 rounded-lg" />
                <Shimmer className="h-4 w-full max-w-md rounded-full" />
            </div>
            <Shimmer className="h-56 rounded-2xl" />
            <Shimmer className="h-40 rounded-2xl" />
        </main>
    );
}
