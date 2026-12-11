import {crossings, detailLine, formatAgo, formatCountdown, levelFor, parseCache, summaryLine, visibleProviders} from './limitsParse.js';
import {DEFAULT_CONFIG, execQuote, mergeConfig, serviceUnit, timerUnit} from './limitsConfig.js';

function assert(ok, message) {
    if (!ok)
        throw new Error(`FAIL: ${message}`);
}

const NOW = Date.parse('2026-12-11T12:00:00Z');

const cache = (claudeFive, extra = []) => JSON.stringify({
    version: 1,
    updated_at: '2026-12-11T11:59:00Z',
    interval: 120,
    providers: [
        {id: 'openrouter', name: 'OpenRouter', status: 'missing', windows: [], error: 'no OpenRouter key saved'},
        {id: 'codex', name: 'Codex', status: 'stale', plan: 'plus', fetched_at: '2026-12-11T11:00:00Z', error: 'rate limited', windows: [
            {label: '5h', used_percent: 40, resets_at: '2026-12-11T11:30:00Z'},
            {label: 'Week', used_percent: 22, resets_at: '2026-12-15T00:00:00Z'},
        ]},
        {id: 'claude', name: 'Claude', status: 'ok', plan: 'max', fetched_at: '2026-12-11T11:58:00Z', error: null, windows: [
            {label: '5h', used_percent: claudeFive, resets_at: '2026-12-11T14:10:00Z'},
            {label: 'Week', used_percent: 130, resets_at: '2026-12-15T00:00:00Z'},
        ]},
        {id: 'gemini', name: 'Gemini', status: 'error', windows: [], error: 'HTTP 500'},
        {id: 'unknown', name: 'Nope', status: 'ok', windows: []},
        ...extra,
    ],
});

const parsed = parseCache(cache(42), NOW);
assert(parsed.updatedAt === Date.parse('2026-12-11T11:59:00Z'), 'updated at');
assert(parsed.providers.map(p => p.id).join() === 'claude,codex,gemini,openrouter', 'known providers in fixed order');
assert(visibleProviders(parsed).map(p => p.id).join() === 'claude,codex,gemini', 'missing providers hidden');
const [claude, codex, gemini] = visibleProviders(parsed);
assert(claude.windows[1].percent === 100, 'percent clamps');
assert(codex.windows[0].percent === 0 && codex.windows[0].resetsAt === null, 'a window past its reset reads 0%');
assert(parseCache('{"version":2,"providers":[]}', NOW) === null, 'unknown version');
assert(parseCache('nope', NOW) === null, 'bad json');

assert(levelFor(69.9, 70, 90) === 'ok' && levelFor(70, 70, 90) === 'warn' && levelFor(95, 70, 90) === 'critical', 'levels');
assert(levelFor(undefined, 70, 90) === 'none', 'no data level');

assert(formatCountdown(30 * 1000) === 'under a minute', 'seconds');
assert(formatCountdown(12 * 60 * 1000) === '12m', 'minutes');
assert(formatCountdown((2 * 60 + 10) * 60 * 1000) === '2h 10m', 'hours and minutes');
assert(formatCountdown(3 * 24 * 3600 * 1000) === '3d', 'whole days');
assert(formatAgo(20 * 1000) === 'just now' && formatAgo(5 * 60 * 1000) === '5 min ago' && formatAgo(3 * 3600 * 1000) === '3 h ago', 'ago');

assert(summaryLine(claude) === '5h 42% · Week 100%', `summary (${summaryLine(claude)})`);
assert(summaryLine(gemini) === 'HTTP 500', 'error summary');
assert(detailLine(claude, NOW) === '5h resets in 2h 10m · read 2 min ago', `detail (${detailLine(claude, NOW)})`);
assert(detailLine(codex, NOW).endsWith('read 1 h ago · rate limited'), `stale detail (${detailLine(codex, NOW)})`);

assert(crossings(null, parsed, 90).length === 0, 'no alert on the first read');
const hot = parseCache(cache(93), NOW);
const found = crossings(parsed, hot, 90);
assert(found.length === 1 && found[0].label === '5h' && found[0].percent === 93, 'alert when a window crosses');
assert(crossings(hot, parseCache(cache(95), NOW), 90).length === 0, 'no repeat while it stays high');

assert(JSON.stringify(mergeConfig(null)) === JSON.stringify(DEFAULT_CONFIG), 'defaults');
const merged = mergeConfig({interval: 5, providers: {cursor: true, claude: 'no', bogus: true}});
assert(merged.interval === 60 && merged.providers.cursor === true && merged.providers.claude === true && !('bogus' in merged.providers), 'config merge');
assert(execQuote('/home/k ao/100%/a"b') === '"/home/k ao/100%%/a\\"b"', `exec quoting (${execQuote('/home/k ao/100%/a"b')})`);
assert(serviceUnit('/usr/bin/python3', '/x/nublet-limits.py').includes('ExecStart="/usr/bin/python3" -I "/x/nublet-limits.py"'), 'service unit');
assert(timerUnit().includes('OnUnitActiveSec=60s') && timerUnit().includes('WantedBy=timers.target'), 'timer unit');

(globalThis.print ?? console.log)('limits: all checks passed');
