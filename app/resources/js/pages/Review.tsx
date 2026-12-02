import { Link } from '@inertiajs/react';
import type { ReviewProps } from '@/types';

// Placeholder until T5.2.
export default function Review({ library, groups }: ReviewProps) {
    return (
        <main className="p-8">
            <Link href="/">Home</Link>
            <h1 className="text-xl font-semibold">{library.name}</h1>
            <p>{groups.total} groups to review</p>
        </main>
    );
}
