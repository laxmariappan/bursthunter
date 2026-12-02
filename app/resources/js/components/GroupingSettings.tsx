import { Form } from '@inertiajs/react';
import { secondaryButton } from '@/components/styles';
import type { Library } from '@/types';

const fields = [
    {
        name: 'burst_gap_secs',
        label: 'Burst gap (seconds)',
        hint: 'Shots further apart than this start a new burst.',
        max: 3600,
    },
    {
        name: 'similar_threshold',
        label: 'Similarity threshold (0–64)',
        hint: 'Higher lets more different shots share a burst.',
        max: 64,
    },
] as const;

/** PRD S3. Saving regroups the library from what the last scan measured. */
export default function GroupingSettings({ library }: { library: Library }) {
    return (
        <details className="text-sm">
            <summary className="cursor-pointer text-neutral-500 select-none dark:text-neutral-400">
                Grouping settings
            </summary>
            <Form
                // New saved values are new defaults.
                key={`${library.burst_gap_secs}-${library.similar_threshold}`}
                action={`/libraries/${library.id}/settings`}
                method="patch"
                options={{ preserveScroll: true }}
                className="flex flex-col gap-3 pt-3"
            >
                {({ errors, processing }) => (
                    <>
                        <div className="grid gap-3 sm:grid-cols-2">
                            {fields.map(({ name, label, hint, max }) => {
                                const id = `library-${library.id}-${name}`;

                                return (
                                    <div key={name} className="flex flex-col gap-1">
                                        <label htmlFor={id} className="font-medium">
                                            {label}
                                        </label>
                                        <input
                                            id={id}
                                            type="number"
                                            name={name}
                                            defaultValue={library[name]}
                                            min={0}
                                            max={max}
                                            step={1}
                                            required
                                            aria-describedby={`${id}-hint`}
                                            aria-invalid={errors[name] !== undefined}
                                            className="w-32 rounded-xl border border-neutral-300 bg-transparent px-3 py-2 tabular-nums focus:border-sky-500 focus:outline-2 focus:outline-sky-500/40 dark:border-white/15"
                                        />
                                        <p id={`${id}-hint`} className="text-neutral-500 dark:text-neutral-400">
                                            {hint}
                                        </p>
                                        {errors[name] && (
                                            <p role="alert" className="text-red-600 dark:text-red-400">
                                                {errors[name]}
                                            </p>
                                        )}
                                    </div>
                                );
                            })}
                        </div>
                        {errors.library && (
                            <p role="alert" className="text-red-600 dark:text-red-400">
                                {errors.library}
                            </p>
                        )}
                        <button type="submit" disabled={processing} className={`${secondaryButton} self-start`}>
                            {processing ? 'Saving…' : 'Regroup'}
                        </button>
                    </>
                )}
            </Form>
        </details>
    );
}
