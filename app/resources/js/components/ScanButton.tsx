import { Form } from '@inertiajs/react';
import { primaryButton, secondaryButton } from '@/components/styles';

interface Props {
    id: number;
    label: string;
    primary?: boolean;
}

export default function ScanButton({ id, label, primary = false }: Props) {
    return (
        <Form action={`/libraries/${id}/scan`} method="post" options={{ preserveScroll: true }}>
            {({ processing }) => (
                <button type="submit" disabled={processing} className={primary ? primaryButton : secondaryButton}>
                    {processing ? 'Starting…' : label}
                </button>
            )}
        </Form>
    );
}
