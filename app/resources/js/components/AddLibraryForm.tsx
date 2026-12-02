import { Form } from '@inertiajs/react';
import { AccessHelp } from '@/components/PermissionHelp';
import { panel, primaryButton } from '@/components/styles';
import type { LibraryKind } from '@/types';

interface Props {
    kind: LibraryKind;
    title: string;
    hint: string;
    submit: string;
    placeholder: string;
    defaultPath?: string;
}

export default function AddLibraryForm({ kind, title, hint, submit, placeholder, defaultPath = '' }: Props) {
    const input = `${kind}-path`;

    return (
        <Form
            action="/libraries"
            method="post"
            options={{ preserveScroll: true }}
            resetOnSuccess={['path']}
            className={`${panel} flex flex-col gap-3`}
        >
            {({ errors, processing }) => {
                const problem: string | undefined = errors.path ?? errors.kind;

                return (
                    <>
                        <div className="flex flex-col gap-1">
                            <label htmlFor={input} className="font-medium">
                                {title}
                            </label>
                            <p id={`${input}-hint`} className="text-sm text-neutral-500 dark:text-neutral-400">
                                {hint}
                            </p>
                        </div>

                        <input type="hidden" name="kind" value={kind} />
                        <input
                            id={input}
                            type="text"
                            name="path"
                            defaultValue={defaultPath}
                            placeholder={placeholder}
                            required
                            maxLength={4096}
                            autoComplete="off"
                            autoCapitalize="off"
                            spellCheck={false}
                            aria-invalid={problem !== undefined}
                            aria-describedby={`${input}-hint`}
                            className="w-full rounded-xl border border-neutral-300 bg-transparent px-3 py-2 font-mono text-sm placeholder:text-neutral-400 focus:border-sky-500 focus:outline-2 focus:outline-sky-500/40 dark:border-white/15 dark:placeholder:text-neutral-600"
                        />

                        {errors.permission_denied ? (
                            <AccessHelp kind={kind}>
                                <button type="submit" disabled={processing} className={primaryButton}>
                                    {processing ? 'Retrying…' : 'Retry'}
                                </button>
                            </AccessHelp>
                        ) : (
                            problem && (
                                <p role="alert" className="text-sm text-red-600 dark:text-red-400">
                                    {problem}
                                </p>
                            )
                        )}

                        {/* The permission help has its own Retry. */}
                        {!errors.permission_denied && (
                            <button
                                type="submit"
                                disabled={processing}
                                className={`${primaryButton} mt-auto self-start`}
                            >
                                {processing ? 'Adding…' : submit}
                            </button>
                        )}
                    </>
                );
            }}
        </Form>
    );
}
