import type { ReactNode } from 'react';
import { alert } from '@/components/styles';
import type { LibraryKind } from '@/types';

interface HelpProps {
    title: string;
    intro: string;
    steps: string[];
    children?: ReactNode;
}

function Help({ title, intro, steps, children }: HelpProps) {
    return (
        <section role="alert" className={`${alert} flex flex-col items-start gap-3`}>
            <h4 className="text-base font-semibold">{title}</h4>
            <p>{intro}</p>
            <ol className="flex list-decimal flex-col gap-1 pl-5">
                {steps.map((step) => (
                    <li key={step}>{step}</li>
                ))}
            </ol>
            {children}
        </section>
    );
}

/** PRD P4: reading was refused. `children` is the Retry button. */
export function AccessHelp({ kind, children }: { kind: LibraryKind; children: ReactNode }) {
    if (kind === 'folder') {
        return (
            <Help
                title="BurstHunter may not read this folder"
                intro="Nothing was changed. macOS or the folder’s permissions are keeping BurstHunter out."
                steps={[
                    'Open System Settings → Privacy & Security, and allow the terminal or app running BurstHunter under Files and Folders (or Full Disk Access).',
                    'Check in Finder (Get Info) that your account may read the folder.',
                    'Come back here and retry.',
                ]}
            >
                {children}
            </Help>
        );
    }

    return (
        <Help
            title="Give Full Disk Access to the terminal or app running BurstHunter"
            intro="macOS protects your Photos library. BurstHunter only ever reads it."
            steps={[
                'Open System Settings → Privacy & Security → Full Disk Access.',
                'Turn on the terminal or app you started BurstHunter from. If it is not listed, add it with +.',
                'Quit that terminal or app, open it again and start BurstHunter.',
                'Come back here and retry.',
            ]}
        >
            {children}
        </Help>
    );
}

/** PRD P5: macOS refused to let BurstHunter control Photos. */
export function AutomationHelp({ path }: { path: string }) {
    return (
        <Help
            title="Allow BurstHunter to control Photos"
            intro="macOS did not let BurstHunter make albums. No photo was moved or deleted."
            steps={[
                'Open System Settings → Privacy & Security → Automation.',
                'Under the terminal or app running BurstHunter, turn on Photos.',
                'Open this library in Photos, then try again with the buttons here.',
            ]}
        >
            <OpenLibraryWarning path={path} />
        </Help>
    );
}

export function OpenLibraryWarning({ path }: { path: string }) {
    return (
        <p className="font-medium">
            BurstHunter’s scripts act on whichever library Photos has open. Make sure it is this one:{' '}
            <span className="font-mono text-xs break-all">{path}</span>
        </p>
    );
}
