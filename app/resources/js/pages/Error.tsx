import { Link } from '@inertiajs/react';
import Logo from '@/components/Logo';
import { secondaryButton } from '@/components/styles';

interface Props {
    error: {
        status: number;
        message: string;
    };
}

export default function Error({ error }: Props) {
    return (
        <main className="flex min-h-screen flex-col items-center justify-center gap-6 px-6 text-center">
            <Logo className="size-14" />
            <div className="flex flex-col gap-2">
                <h1 className="text-3xl font-semibold">{error.status}</h1>
                <p className="text-neutral-500 dark:text-neutral-400">{error.message}</p>
            </div>
            <Link href="/" className={secondaryButton}>
                Back to your libraries
            </Link>
        </main>
    );
}
