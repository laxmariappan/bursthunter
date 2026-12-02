import { Link } from '@inertiajs/react';
import type { HomeProps } from '@/types';

// Placeholder until T5.1.
export default function Home({ libraries }: HomeProps) {
    return (
        <main className="p-8">
            <h1 className="text-xl font-semibold">BurstHunter</h1>
            <ul>
                {libraries.map((library) => (
                    <li key={library.id}>
                        <Link href={`/libraries/${library.id}/review`}>{library.name}</Link> ({library.status})
                    </li>
                ))}
            </ul>
        </main>
    );
}
