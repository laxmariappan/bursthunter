import { AccessHelp } from '@/components/PermissionHelp';
import ScanButton from '@/components/ScanButton';
import { alert } from '@/components/styles';
import type { LibraryError, LibraryKind, LibraryProgress } from '@/types';

const titles: Record<LibraryError, string> = {
    permission_denied: 'Permission needed',
    not_found: 'Library not found',
    unsupported: 'This library cannot be scanned',
    busy: 'The library was busy',
    failed: 'The scan did not finish',
};

/** Why the last scan or regroup failed. A refused permission gets its own help, with the Retry button. */
export default function LibraryProblem({ progress, kind }: { progress: LibraryProgress; kind: LibraryKind }) {
    if (progress.status !== 'error') return null;

    if (progress.error_kind === 'permission_denied') {
        return (
            <AccessHelp kind={kind}>
                <ScanButton id={progress.id} label="Retry" primary />
            </AccessHelp>
        );
    }

    return (
        <div role="alert" className={`${alert} flex flex-col gap-1`}>
            <p className="font-medium">{titles[progress.error_kind ?? 'failed']}</p>
            <p>{progress.error}</p>
        </div>
    );
}
