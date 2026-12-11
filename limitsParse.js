export const ORDER = ['claude', 'codex', 'gemini', 'copilot', 'cursor', 'openrouter'];

export const MARKS = {
    claude: 'Cl',
    codex: 'Cx',
    gemini: 'Ge',
    copilot: 'Co',
    cursor: 'Cu',
    openrouter: 'OR',
};

const MINUTE = 60 * 1000;
const HOUR = 60 * MINUTE;
const DAY = 24 * HOUR;

function toMillis(value) {
    if (typeof value !== 'string' || !value)
        return null;
    const ms = Date.parse(value);
    return Number.isNaN(ms) ? null : ms;
}

function normalizeWindow(raw, now) {
    if (!raw || typeof raw.used_percent !== 'number')
        return null;
    const resetsAt = toMillis(raw.resets_at);
    const reset = resetsAt !== null && resetsAt <= now;
    return {
        label: String(raw.label ?? ''),
        percent: reset ? 0 : Math.max(0, Math.min(100, raw.used_percent)),
        resetsAt: reset ? null : resetsAt,
    };
}

export function parseCache(text, now) {
    let raw;
    try {
        raw = JSON.parse(text);
    } catch {
        return null;
    }
    if (!raw || raw.version !== 1 || !Array.isArray(raw.providers))
        return null;
    const providers = raw.providers
        .filter(p => p && ORDER.includes(p.id))
        .map(p => ({
            id: p.id,
            name: String(p.name ?? p.id),
            status: ['ok', 'stale', 'error', 'missing'].includes(p.status) ? p.status : 'error',
            plan: typeof p.plan === 'string' && p.plan ? p.plan : null,
            windows: (Array.isArray(p.windows) ? p.windows : []).map(w => normalizeWindow(w, now)).filter(Boolean),
            fetchedAt: toMillis(p.fetched_at),
            error: typeof p.error === 'string' ? p.error : null,
        }))
        .sort((a, b) => ORDER.indexOf(a.id) - ORDER.indexOf(b.id));
    return {updatedAt: toMillis(raw.updated_at), providers};
}

export function visibleProviders(cache) {
    return (cache?.providers ?? []).filter(p => p.status !== 'missing');
}

export function levelFor(percent, warn, critical) {
    if (typeof percent !== 'number')
        return 'none';
    if (percent >= critical)
        return 'critical';
    if (percent >= warn)
        return 'warn';
    return 'ok';
}

export function formatCountdown(ms) {
    if (ms === null || ms === undefined)
        return '';
    if (ms < MINUTE)
        return 'under a minute';
    const days = Math.floor(ms / DAY);
    const hours = Math.floor(ms % DAY / HOUR);
    const minutes = Math.floor(ms % HOUR / MINUTE);
    if (days)
        return hours ? `${days}d ${hours}h` : `${days}d`;
    if (hours)
        return minutes ? `${hours}h ${minutes}m` : `${hours}h`;
    return `${minutes}m`;
}

export function formatAgo(ms) {
    if (ms === null || ms === undefined)
        return 'never';
    if (ms < MINUTE)
        return 'just now';
    if (ms < HOUR)
        return `${Math.floor(ms / MINUTE)} min ago`;
    if (ms < DAY)
        return `${Math.floor(ms / HOUR)} h ago`;
    return `${Math.floor(ms / DAY)} d ago`;
}

export function summaryLine(provider) {
    if (provider.status === 'error')
        return provider.error ?? 'Couldn\'t read';
    if (!provider.windows.length)
        return 'No limit';
    return provider.windows.slice(0, 2).map(w => `${w.label} ${Math.round(w.percent)}%`).join(' · ');
}

export function detailLine(provider, now) {
    if (provider.status === 'error')
        return provider.error ?? 'Couldn\'t read';
    const parts = [];
    const next = provider.windows.slice(0, 2).filter(w => w.resetsAt !== null).sort((a, b) => a.resetsAt - b.resetsAt)[0];
    if (next)
        parts.push(`${next.label} resets in ${formatCountdown(next.resetsAt - now)}`);
    parts.push(provider.fetchedAt === null ? 'never read' : `read ${formatAgo(now - provider.fetchedAt)}`);
    if (provider.status === 'stale' && provider.error)
        parts.push(provider.error);
    return parts.join(' · ');
}

export function accessibleText(provider, now) {
    const windows = provider.windows.map(w => {
        const reset = w.resetsAt === null ? '' : `, resets in ${formatCountdown(w.resetsAt - now)}`;
        return `${w.label} ${Math.round(w.percent)} percent used${reset}`;
    });
    return [provider.name, ...windows, provider.status === 'ok' ? null : provider.error].filter(Boolean).join('. ');
}

export function crossings(previous, next, critical) {
    if (!previous || !next)
        return [];
    const before = new Map();
    for (const p of previous.providers)
        for (const w of p.windows)
            before.set(`${p.id}:${w.label}`, w.percent);
    const found = [];
    for (const p of next.providers) {
        if (p.status !== 'ok')
            continue;
        for (const w of p.windows) {
            const was = before.get(`${p.id}:${w.label}`);
            if (w.percent >= critical && (was === undefined || was < critical))
                found.push({id: p.id, name: p.name, label: w.label, percent: Math.round(w.percent)});
        }
    }
    return found;
}
