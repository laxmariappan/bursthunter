import { type MouseEvent, useState } from 'react';
import { Shimmer } from '@/components/Skeleton';
import { secondaryButton } from '@/components/styles';
import { plural } from '@/lib/format';
import type { ReviewGroup, ReviewPhoto } from '@/types';

const numbers = new Intl.NumberFormat('en-US', { maximumFractionDigits: 1 });
const dates = new Intl.DateTimeFormat('en-US', { dateStyle: 'medium', timeStyle: 'short' });

/** A mouse click leaves the focus alone, so that `Enter` still means "next group" afterwards. */
const keepFocus = (event: MouseEvent) => event.preventDefault();

interface Props {
    group: ReviewGroup;
    active: boolean;
    /** No decisions can be made just now. */
    locked: boolean;
    onActivate: () => void;
    onToggle: (photoId: number) => void;
    onKeepAll: () => void;
    onRejectOthers: () => void;
    onOpen: (photo: ReviewPhoto) => void;
}

export default function GroupCard({
    group,
    active,
    locked,
    onActivate,
    onToggle,
    onKeepAll,
    onRejectOthers,
    onOpen,
}: Props) {
    const first = group.photos[0];
    const title = group.kind === 'burst' ? 'Burst' : 'Duplicates';

    return (
        <section
            id={`group-${group.id}`}
            aria-label={`${title}, ${plural(group.photos.length, 'photo')}`}
            aria-current={active || undefined}
            onPointerDown={onActivate}
            onFocus={onActivate}
            className={`flex scroll-mt-4 flex-col gap-4 rounded-2xl border p-4 transition-colors ${
                active
                    ? 'border-neutral-400 bg-neutral-50 dark:border-white/40 dark:bg-white/5'
                    : 'border-neutral-200 dark:border-white/10'
            }`}
        >
            <header className="flex flex-wrap items-center justify-between gap-3">
                <div className="flex flex-wrap items-center gap-2 text-sm">
                    <h2 className="rounded-full bg-neutral-200 px-2.5 py-0.5 font-medium dark:bg-white/10">{title}</h2>
                    <p className="text-neutral-500 dark:text-neutral-400">
                        {plural(group.photos.length, 'photo')}
                        {first && ` · ${dates.format(first.captured_at_ms)}`}
                    </p>
                </div>
                <div className="flex gap-2">
                    <button
                        type="button"
                        disabled={locked}
                        onMouseDown={keepFocus}
                        onClick={onKeepAll}
                        className={secondaryButton}
                    >
                        Keep all
                    </button>
                    <button
                        type="button"
                        disabled={locked}
                        onMouseDown={keepFocus}
                        onClick={onRejectOthers}
                        className={secondaryButton}
                    >
                        Reject others
                    </button>
                </div>
            </header>

            <ol className="grid grid-cols-2 gap-4 sm:grid-cols-3 lg:grid-cols-5">
                {group.photos.map((photo, index) => (
                    <Thumb
                        key={photo.id}
                        photo={photo}
                        locked={locked}
                        position={index < 9 ? index + 1 : null}
                        onToggle={() => onToggle(photo.id)}
                        onOpen={() => onOpen(photo)}
                    />
                ))}
            </ol>
        </section>
    );
}

interface ThumbProps {
    photo: ReviewPhoto;
    locked: boolean;
    /** The key that picks this photo. */
    position: number | null;
    onToggle: () => void;
    onOpen: () => void;
}

function Thumb({ photo, locked, position, onToggle, onOpen }: ThumbProps) {
    const [image, setImage] = useState<'loading' | 'shown' | 'missing'>('loading');
    const rejected = photo.decision === 'reject';
    const kept = photo.decision === 'keep';
    let opacity = rejected ? 'opacity-35' : '';
    if (image === 'loading') opacity = 'opacity-0';

    return (
        <li className="flex flex-col gap-2">
            <div className="relative">
                <button
                    type="button"
                    data-thumb
                    disabled={locked}
                    aria-pressed={kept}
                    aria-label={`Keep ${photo.name}${photo.is_best ? ', the best shot' : ''}`}
                    title={photo.name}
                    onMouseDown={keepFocus}
                    onClick={onToggle}
                    className={`relative grid aspect-4/3 w-full scroll-mb-44 place-items-center overflow-hidden rounded-xl bg-neutral-100 focus-visible:outline-2 focus-visible:outline-offset-4 focus-visible:outline-neutral-500 dark:bg-white/5 ${
                        photo.is_best
                            ? 'ring-2 ring-sky-500 ring-offset-2 ring-offset-white dark:ring-offset-neutral-950'
                            : ''
                    }`}
                >
                    {image === 'loading' && <Shimmer className="absolute inset-0 !bg-neutral-200 dark:!bg-white/10" />}
                    {image === 'missing' ? (
                        <span className="text-xs text-neutral-500 dark:text-neutral-400">No preview</span>
                    ) : (
                        <img
                            src={photo.thumb_url}
                            alt=""
                            loading="lazy"
                            decoding="async"
                            onLoad={() => setImage('shown')}
                            onError={() => setImage('missing')}
                            className={`absolute inset-0 size-full object-contain transition-opacity ${opacity}`}
                        />
                    )}
                </button>

                <div className="pointer-events-none absolute inset-x-2 top-2 flex items-start gap-1.5">
                    {position !== null && (
                        <span className="grid size-6 place-items-center rounded-md bg-black/60 text-xs font-medium text-white">
                            {position}
                        </span>
                    )}
                    {photo.is_best && (
                        <span className="rounded-full bg-sky-700 px-2 py-1 text-xs leading-4 font-semibold text-white">
                            Best
                        </span>
                    )}
                    {(kept || rejected) && (
                        <span
                            aria-hidden="true"
                            className={`ml-auto grid size-6 place-items-center rounded-full text-sm font-bold text-white ${
                                kept ? 'bg-emerald-600' : 'bg-neutral-600/90'
                            }`}
                        >
                            {kept ? '✓' : '✕'}
                        </span>
                    )}
                </div>

                <button
                    type="button"
                    aria-label={`Open ${photo.name}`}
                    title="Open photo"
                    onMouseDown={keepFocus}
                    onClick={onOpen}
                    className="absolute right-2 bottom-2 grid size-8 scroll-mb-44 place-items-center rounded-full bg-black/60 text-white hover:bg-black/80 focus-visible:outline-2 focus-visible:outline-sky-500"
                >
                    <svg viewBox="0 0 16 16" aria-hidden="true" className="size-4" fill="none" stroke="currentColor">
                        <path d="M9.5 2.5h4v4M13.5 2.5 9 7M6.5 13.5h-4v-4M2.5 13.5 7 9" strokeWidth="1.5" />
                    </svg>
                </button>
            </div>

            <p className="flex flex-wrap justify-between gap-x-2 text-xs text-neutral-500 tabular-nums dark:text-neutral-400">
                <span>Score {photo.score === null ? '–' : Math.floor(photo.score)}</span>
                <span>Sharpness {numbers.format(photo.sharpness)}</span>
            </p>
        </li>
    );
}
