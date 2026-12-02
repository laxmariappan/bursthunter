import { Form } from '@inertiajs/react';
import { type ReactNode, useEffect, useRef, useState } from 'react';
import { alert, primaryButton, secondaryButton } from '@/components/styles';

interface Props {
    /** Where the confirmed `POST` goes. */
    action: string;
    /** The key of the refusal in the validation errors. */
    errorKey: 'apply' | 'undo';
    label: string;
    title: string;
    confirm: string;
    disabled: boolean;
    primary?: boolean;
    /** What will happen. */
    children: ReactNode;
}

/** A button that first says what will happen, and posts only once that is confirmed. */
export default function ConfirmAction({ label, disabled, primary = false, ...dialog }: Props) {
    const [open, setOpen] = useState(false);

    return (
        <>
            <button
                type="button"
                disabled={disabled}
                onClick={() => setOpen(true)}
                className={primary ? primaryButton : secondaryButton}
            >
                {label}
            </button>
            {open && <ConfirmDialog {...dialog} disabled={disabled} onClose={() => setOpen(false)} />}
        </>
    );
}

type DialogProps = Omit<Props, 'label' | 'primary'> & { onClose: () => void };

function ConfirmDialog({ action, errorKey, title, confirm, disabled, children, onClose }: DialogProps) {
    const dialog = useRef<HTMLDialogElement>(null);
    const [failure, setFailure] = useState<string | null>(null);

    useEffect(() => {
        if (!dialog.current?.open) dialog.current?.showModal();
    }, []);

    function fail(message: string) {
        setFailure(message);
        return false;
    }

    return (
        <dialog
            ref={dialog}
            aria-label={title}
            onClose={onClose}
            className="m-auto w-[min(32rem,calc(100%-2rem))] rounded-2xl border border-neutral-200 bg-white p-6 text-neutral-900 backdrop:bg-black/60 dark:border-white/15 dark:bg-neutral-900 dark:text-neutral-100"
        >
            <Form
                action={action}
                method="post"
                options={{ preserveScroll: true }}
                onBefore={() => setFailure(null)}
                onSuccess={() => dialog.current?.close()}
                onNetworkError={() => fail('Cannot reach BurstHunter. Check that it is running, then try again.')}
                onHttpException={() => fail('BurstHunter could not do that. Its log has the details.')}
                className="flex flex-col gap-4"
            >
                {({ errors, processing }) => {
                    const problem: string | null = failure ?? errors[errorKey] ?? null;

                    return (
                        <>
                            <h2 className="text-lg font-semibold">{title}</h2>
                            <div className="flex flex-col gap-3 text-sm">{children}</div>
                            {problem && (
                                <p role="alert" className={alert}>
                                    {problem}
                                </p>
                            )}
                            <div className="flex flex-wrap justify-end gap-2">
                                <button
                                    type="button"
                                    disabled={processing}
                                    onClick={() => dialog.current?.close()}
                                    className={secondaryButton}
                                >
                                    Cancel
                                </button>
                                <button type="submit" disabled={processing || disabled} className={primaryButton}>
                                    {processing ? 'Starting…' : confirm}
                                </button>
                            </div>
                        </>
                    );
                }}
            </Form>
        </dialog>
    );
}
