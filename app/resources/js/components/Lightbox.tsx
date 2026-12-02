import { useEffect, useRef, useState } from 'react';
import { formatBytes } from '@/lib/format';
import type { ReviewPhoto } from '@/types';

/** One photo at full size. `/full` is only asked for while this is open. `Esc` closes it. */
export default function Lightbox({ photo, onClose }: { photo: ReviewPhoto; onClose: () => void }) {
    const dialog = useRef<HTMLDialogElement>(null);
    const [image, setImage] = useState<'loading' | 'shown' | 'failed'>('loading');

    useEffect(() => {
        if (!dialog.current?.open) dialog.current?.showModal();
    }, []);

    return (
        <dialog
            ref={dialog}
            aria-label={photo.name}
            onClose={onClose}
            className="fixed inset-0 size-full max-h-none max-w-none bg-black/95 p-4 text-white backdrop:bg-black"
        >
            <div className="flex size-full flex-col gap-3">
                <div className="flex items-center justify-between gap-4 text-sm">
                    <p className="min-w-0 truncate text-neutral-300">
                        {photo.name} · {photo.width} × {photo.height} · {formatBytes(photo.size_bytes)}
                    </p>
                    <button
                        type="button"
                        onClick={() => dialog.current?.close()}
                        className="shrink-0 rounded-full border border-white/20 px-4 py-2 hover:bg-white/10 focus-visible:outline-2 focus-visible:outline-sky-500"
                    >
                        Close (Esc)
                    </button>
                </div>
                <div className="relative flex min-h-0 flex-1 items-center justify-center">
                    {image === 'loading' && (
                        <p role="status" className="absolute text-neutral-400 motion-safe:animate-pulse">
                            Loading photo…
                        </p>
                    )}
                    {image === 'failed' ? (
                        <p role="alert">This photo could not be opened. It may have been moved.</p>
                    ) : (
                        <img
                            src={photo.full_url}
                            alt={photo.name}
                            onLoad={() => setImage('shown')}
                            onError={() => setImage('failed')}
                            className={`max-h-full max-w-full object-contain transition-opacity ${image === 'loading' ? 'opacity-0' : ''}`}
                        />
                    )}
                </div>
            </div>
        </dialog>
    );
}
