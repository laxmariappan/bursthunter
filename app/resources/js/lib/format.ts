const numbers = new Intl.NumberFormat('en-US');

export function formatCount(count: number): string {
    return numbers.format(count);
}

/** `1 photo`, `2,014 photos`. */
export function plural(count: number, one: string, many = `${one}s`): string {
    return `${formatCount(count)} ${count === 1 ? one : many}`;
}

/** Decimal units, as Finder shows them. */
export function formatBytes(bytes: number): string {
    const units = ['KB', 'MB', 'GB', 'TB'];
    if (bytes < 1000) return `${bytes} B`;

    let value = bytes / 1000;
    let unit = 0;
    while (value >= 999.95 && unit < units.length - 1) {
        value /= 1000;
        unit += 1;
    }

    return `${value.toFixed(value < 100 ? 1 : 0)} ${units[unit]}`;
}
