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
//   DELETE /batches/{id}              forget a batch that cannot be undone (`Library.can_forget_batch`)
//   GET   /photos/{id}/thumb, /full  images (`ReviewPhoto.thumb_url`, `full_url`); 404 if there is nothing to show
//   POST  /libraries/{id}/apply       { rejects_fingerprint }: move rejects, or add them to Photos albums (queued)
//   POST  /batches/{id}/undo          take back `Library.undo_batch` (queued)

export type LibraryKind = 'folder' | 'apple_photos';

/** `applying` and `undoing`: decisions, scans and settings are refused until it ends. */
export type LibraryStatus = 'idle' | 'scanning' | 'grouping' | 'applying' | 'undoing' | 'ready' | 'error';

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
    /** Names exactly the pending rejects. Send it back to confirm an apply: it is refused if they have changed. */
    rejects_fingerprint: string;
    /** Of `groups`, those with every photo rejected: apply leaves them alone. Warn before applying. */
    groups_all_rejected: number;
}

/** `applying`: queued or running. `partial`: apply or undo did only part of its work; see `error`. */
export type BatchStatus = 'applying' | 'applied' | 'partial' | 'undone';

/**
 * `not_authorized`: show the Automation help (PRD P5). `nothing_found`: Photos probably has another library
 * open. `albums_gone`: undo did not find the albums there. `conflicts`: undo moved nothing, see `problems`.
 */
export type BatchError =
    | 'interrupted'
    | 'cancelled'
    | 'files_failed'
    | 'conflicts'
    | 'library_not_found'
    | 'not_authorized'
    | 'not_responding'
    | 'nothing_found'
    | 'partly_found'
    | 'albums_gone'
    | 'failed';

export interface Batch {
    id: number;
    status: BatchStatus;
    /** Moved or, in Apple Photos, added to the review album: "X photos, Y MB moved" (PRD F9). */
    files_moved: number;
    bytes_moved: number;
    files_failed: number;
    /** Groups left alone so that one photo of each stays. */
    groups_skipped: number;
    /** A message for the user. It can be set without `error_kind`, as a notice. */
    error: string | null;
    error_kind: BatchError | null;
    /** The first 100 photos that failed, paths relative to the library. */
    problems: { path: string; reason: string }[];
    /** Apple Photos: names of the albums BurstHunter made. */
    albums: string[];
    created_at: string;
    undone_at: string | null;
}

export interface Library extends LibraryProgress {
    kind: LibraryKind;
    name: string;
    path: string;
    burst_gap_secs: number;
    similar_threshold: number;
    stats: LibraryStats;
    /** The batch last worked on: its result. */
    last_batch: Batch | null;
    /** What `POST /batches/{id}/undo` would take back (PRD F10), or null. */
    undo_batch: Batch | null;
    /**
     * `undo_batch` cannot be undone: its folder is gone, or an undo did not find its albums. Offer
     * `DELETE /batches/{id}`, after asking: it forgets the batch, changes no file and queues a scan.
     */
    can_forget_batch: boolean;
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
 * `keeper_id`, `apply` (`POST /libraries/{id}/apply`), `undo` (`POST /batches/{id}/undo`), `forget`
 * (`DELETE /batches/{id}`). `decision` and
 * `action` are also set while an apply or undo has the library. `usePage().flash.toast` may hold a notice.
 *
 * Apply and undo are queued: the response only says that. Poll the status until it is no longer busy, then read
 * the result from `library.last_batch`.
 */
export interface SharedProps {
    name: string;
    status: string | null;
}
