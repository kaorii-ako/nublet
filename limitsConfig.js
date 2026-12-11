export const LIMIT_PROVIDERS = [
    ['claude', 'Claude', 'Claude Code\'s sign-in in ~/.claude; asks Anthropic for your plan\'s 5-hour and weekly use'],
    ['codex', 'Codex', 'Reads the rate limits Codex writes into your local sessions; no network'],
    ['gemini', 'Gemini', 'Gemini CLI\'s Google sign-in; asks Google for your Code Assist quota'],
    ['copilot', 'Copilot', 'Premium requests left this month, through the gh command'],
    ['cursor', 'Cursor', 'Experimental: Cursor\'s sign-in from its local database and its usage page'],
    ['openrouter', 'OpenRouter', 'Spending limit and free requests of the key you save below'],
];

export const DEFAULT_CONFIG = {
    interval: 120,
    providers: {claude: true, codex: true, gemini: true, copilot: true, cursor: false, openrouter: true},
};

export const MIN_INTERVAL = 60;

export function mergeConfig(raw) {
    const config = {interval: DEFAULT_CONFIG.interval, providers: {...DEFAULT_CONFIG.providers}};
    if (raw && typeof raw.interval === 'number' && Number.isFinite(raw.interval))
        config.interval = Math.max(MIN_INTERVAL, Math.round(raw.interval));
    for (const [id, enabled] of Object.entries(raw?.providers ?? {})) {
        if (id in config.providers && typeof enabled === 'boolean')
            config.providers[id] = enabled;
    }
    return config;
}

export function execQuote(arg) {
    return `"${String(arg).replace(/\\/g, '\\\\').replace(/"/g, '\\"').replace(/%/g, '%%')}"`;
}

export const SERVICE_NAME = 'nublet-limits.service';
export const TIMER_NAME = 'nublet-limits.timer';

export function serviceUnit(python, daemonPath) {
    return `[Unit]
Description=Nublet: read AI usage limits

[Service]
Type=oneshot
ExecStart=${execQuote(python)} -I ${execQuote(daemonPath)}
Nice=10
`;
}

export function timerUnit() {
    return `[Unit]
Description=Nublet: read AI usage limits every minute

[Timer]
OnActiveSec=2s
OnStartupSec=20s
OnUnitActiveSec=60s
AccuracySec=10s

[Install]
WantedBy=timers.target
`;
}
