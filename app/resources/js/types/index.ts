// Page props, as the Rust handlers send them (`src/http/handlers/libraries.rs`, `library_reviews.rs`).
//
// Requests (use Inertia's `<Form>`, `useForm` or `router`, which send the CSRF token):
//   POST  /libraries                  { kind: LibraryKind, path }
//   POST  /libraries/{id}/scan
//   GET   /libraries/{id}/status      JSON `LibraryProgress` (poll while busy)
//   GET   /libraries/{id}/review      page `Review`, `?page=N`
//   PATCH /libraries/{id}/settings    { burst_gap_secs: 0..3600, similar_threshold: 0..64 }
//   POST  /photos/{id}/decision       { decision: 'keep' | 'reject' }
//   POST  /groups/{id}/decision       { action: 'keep_all' }
//                                     { action: 'reject_others', keeper_id? }   keys 1-9 send keeper_id
// Each POST and PATCH redirects back: pass `preserveScroll` on the review page.
//   GET   /photos/{id}/thumb, /full  images (`ReviewPhoto.thumb_url`, `full_url`); 404 if there is nothing to show
// Not there yet: apply, undo (T4.4).

export type LibraryKind = 'folder' | 'apple_photos';

export type LibraryStatus = 'idle' | 'scanning' | 'grouping' | 'ready' | 'error';

/** `permission_denied` on a Photos library: show the Full Disk Access help with a retry (PRD P4). */
export type LibraryError = 'permission_denied' | 'not_found' | 'unsupported' | 'busy' | 'failed';

export interface LibraryProgress {
    id: number;
    status: LibraryStatus;
    progress_done: number;
    /** Counts only new or changed photos; 0 until they are listed. */
    progress_total: number;
    /** A message for the user. */
    error: string | null;
    error_kind: LibraryError | null;
    /** Busy, but the work seems lost: offer to scan again. */
    stalled: boolean;
    not_downloaded_count: number;
    hidden_count: number;
    unsupported_count: number;
    problem_count: number;
}

export interface LibraryStats {
    photos: number;
    groups: number;
    rejects_pending: number;
    reclaimable_bytes: number;
}

export interface Library extends LibraryProgress {
    kind: LibraryKind;
    name: string;
    path: string;
    burst_gap_secs: number;
    similar_threshold: number;
    stats: LibraryStats;
}

export interface HomeProps {
    /** Most recently used first: these are also the recent paths (PRD F1). */
    libraries: Library[];
    /** Prefill for "Apple Photos" (PRD P1). */
    default_photos_path: string | null;
}

export interface ReviewPhoto {
    id: number;
    name: string;
    decision: 'keep' | 'reject' | 'none';
    is_best: boolean;
    /** 0 to 100 within the group. */
    score: number | null;
    sharpness: number;
    width: number;
    height: number;
    size_bytes: number;
    captured_at_ms: number;
    thumb_url: string;
    full_url: string;
}

export interface ReviewGroup {
    id: number;
    kind: 'burst' | 'duplicate';
    /** In the order the keys 1 to 9 pick them. */
    photos: ReviewPhoto[];
}

export interface Paginator<T> {
    data: T[];
    current_page: number;
    last_page: number;
    per_page: number;
    total: number;
    from: number | null;
    to: number | null;
    path: string;
    first_page_url: string;
    last_page_url: string;
    prev_page_url: string | null;
    next_page_url: string | null;
    /** Labels hold HTML entities. */
    links: { url: string | null; label: string; page?: number; active: boolean }[];
}

export interface ReviewProps {
    library: Library;
    /** Only groups with two or more photos that have not been moved. */
    groups: Paginator<ReviewGroup>;
}

/**
 * Validation errors arrive in `usePage().props.errors`, one message per field: `path` and `permission_denied`
 * (adding a library), `kind`, `burst_gap_secs`, `similar_threshold`, `library` (busy), `decision`, `action`,
 * `keeper_id`. `usePage().flash.toast` may hold a notice.
 */
export interface SharedProps {
    name: string;
    status: string | null;
}
