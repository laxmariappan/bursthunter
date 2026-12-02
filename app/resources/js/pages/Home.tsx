import { usePage } from '@inertiajs/react';
import AddLibraryForm from '@/components/AddLibraryForm';
import LibraryCard from '@/components/LibraryCard';
import type { HomeProps } from '@/types';

export default function Home({ libraries, default_photos_path }: HomeProps) {
    const { toast } = usePage().flash;

    return (
        <main className="mx-auto flex max-w-4xl flex-col gap-10 px-5 py-10 sm:py-16">
            <header className="flex flex-col gap-2">
                <h1 className="text-3xl font-semibold tracking-tight">BurstHunter</h1>
                <p className="text-neutral-500 dark:text-neutral-400">
                    Keep the best shot of every burst. Everything stays on this computer, and nothing is ever deleted.
                </p>
            </header>

            {typeof toast === 'string' && (
                <p role="status" className="rounded-xl bg-neutral-100 px-4 py-3 text-sm dark:bg-white/10">
                    {toast}
                </p>
            )}

            {libraries.length > 0 && (
                <section aria-labelledby="libraries" className="flex flex-col gap-4">
                    <h2 id="libraries" className="text-sm font-medium text-neutral-500 dark:text-neutral-400">
                        Your libraries
                    </h2>
                    {libraries.map((library) => (
                        <LibraryCard key={library.id} library={library} />
                    ))}
                </section>
            )}

            <section aria-labelledby="add" className="flex flex-col gap-4">
                <h2 id="add" className="text-sm font-medium text-neutral-500 dark:text-neutral-400">
                    {libraries.length > 0 ? 'Add another library' : 'Add your first library to get started'}
                </h2>
                <div className="grid gap-4 md:grid-cols-2">
                    <AddLibraryForm
                        kind="folder"
                        title="Folder"
                        hint="Type the full path of a folder of photos. Subfolders are included."
                        submit="Add Folder"
                        placeholder="/Users/you/Photos/Trip"
                    />
                    <AddLibraryForm
                        kind="apple_photos"
                        title="Apple Photos"
                        hint="Read only. Your picks become albums in Photos, and no photo is moved."
                        submit="Add Apple Photos"
                        placeholder="/Users/you/Pictures/Photos Library.photoslibrary"
                        defaultPath={default_photos_path ?? ''}
                    />
                </div>
            </section>
        </main>
    );
}
