import importlib.util
import json
import os
import sys
import tempfile

sys.dont_write_bytecode = True

DAEMON = os.path.join(os.path.dirname(os.path.abspath(__file__)), '..', 'nublet-limits.py')
spec = importlib.util.spec_from_file_location('nublet_limits', DAEMON)
limits = importlib.util.module_from_spec(spec)
spec.loader.exec_module(limits)

NOW = limits.parse_time('2026-12-11T12:00:00Z')


def check(ok, message):
    if not ok:
        raise AssertionError(f'FAIL: {message}')


check(limits.parse_time(1765454400) == 1765454400, 'epoch seconds')
check(limits.parse_time(1765454400000) == 1765454400, 'epoch milliseconds')
check(limits.parse_time('2026-12-11') == limits.parse_time('2026-12-11T00:00:00Z'), 'plain date is UTC midnight')
check(limits.parse_time('2026-12-11T19:00:00+07:00') == NOW, 'offsets')
check(limits.parse_time('nonsense') is None and limits.parse_time(None) is None, 'bad times')
check(limits.minutes_label(299) == '5h' and limits.minutes_label(10079) == 'Week' and limits.minutes_label(1440) == '1d', 'window labels')

claude = limits.parse_claude_usage({
    'five_hour': {'utilization': 42.4, 'resets_at': '2026-12-11T14:00:00Z'},
    'seven_day': {'utilization': 130, 'resets_at': '2026-12-15T00:00:00Z'},
    'seven_day_opus': None,
})
check([w['label'] for w in claude] == ['5h', 'Week'], 'claude windows')
check(claude[0]['used_percent'] == 42.4 and claude[1]['used_percent'] == 100, 'claude clamps')
check(claude[0]['resets_at'] == '2026-12-11T14:00:00Z', 'claude reset')
check(limits.parse_claude_usage({'usage': {'five_hour': {'utilization': 1, 'resets_at': None}}})[0]['resets_at'] is None, 'nested usage key')

old_line = json.dumps({'timestamp': '2026-12-11T11:00:00Z', 'type': 'event_msg', 'payload': {'type': 'token_count', 'rate_limits': {
    'primary': {'used_percent': 12.0, 'window_minutes': 299, 'resets_in_seconds': 1800},
    'secondary': {'used_percent': 22.0, 'window_minutes': 10079, 'resets_in_seconds': 351406},
}}})
codex = limits.parse_codex_line(old_line, NOW)
check(codex['windows'][0] == {'label': '5h', 'used_percent': 0.0, 'resets_at': None}, 'codex 5h window past its reset reads 0%')
check(codex['windows'][1]['used_percent'] == 22.0 and codex['windows'][1]['label'] == 'Week', 'codex weekly')
new_line = json.dumps({'timestamp': '2026-12-11T11:59:00Z', 'type': 'event_msg', 'payload': {'type': 'token_count', 'rate_limits': {
    'primary': {'used_percent': 55.5, 'window_minutes': 300, 'resets_at': limits.parse_time('2026-12-11T13:00:00Z')},
    'secondary': None, 'plan_type': 'plus',
}}})
codex = limits.parse_codex_line(new_line, NOW)
check(codex['plan'] == 'plus' and len(codex['windows']) == 1 and codex['windows'][0]['resets_at'] == '2026-12-11T13:00:00Z', 'codex resets_at')
check(limits.parse_codex_line('{"payload":{"type":"agent_message"}}', NOW) is None, 'codex skips other events')
check(limits.parse_codex_line('not json', NOW) is None, 'codex skips broken lines')

gemini = limits.parse_gemini_quota({'buckets': [
    {'modelId': 'gemini-2.5-pro', 'remainingFraction': 0.75, 'resetTime': '2026-12-12T00:00:00Z'},
    {'modelId': 'gemini-2.5-pro', 'tokenType': 'REQUESTS', 'remainingFraction': 0.5, 'resetTime': '2026-12-12T00:00:00Z'},
    {'modelId': 'gemini-2.5-flash', 'remainingFraction': 1},
    {'modelId': 'text-embedding', 'remainingFraction': 0.1},
]})
check([(w['label'], w['used_percent']) for w in gemini] == [('Pro', 50.0), ('Flash', 0.0)], 'gemini takes the most used bucket per family')

copilot = limits.parse_copilot({'quota_reset_date': '2027-01-01', 'quota_snapshots': {
    'premium_interactions': {'percent_remaining': 63.2, 'unlimited': False},
    'chat': {'unlimited': True, 'percent_remaining': 100},
    'completions': {'unlimited': True},
}})
check(copilot == [{'label': 'Premium', 'used_percent': 36.8, 'resets_at': '2027-01-01T00:00:00Z'}], 'copilot premium only')

router = limits.parse_openrouter({'data': {'limit': 20, 'limit_remaining': 5, 'limit_reset': 'monthly',
                                           'free_model_daily_requests': {'used': 10, 'limit': 50}}}, NOW)
check(router[0] == {'label': 'Month', 'used_percent': 75.0, 'resets_at': '2027-01-01T00:00:00Z'}, 'openrouter credit limit')
check(router[1] == {'label': 'Free/day', 'used_percent': 20.0, 'resets_at': '2026-12-12T00:00:00Z'}, 'openrouter free requests')
check(limits.parse_openrouter({'data': {'limit': None, 'usage': 3}}, NOW) == [], 'openrouter without a limit')
check(limits.next_reset('weekly', NOW) == limits.parse_time('2026-12-14T00:00:00Z'), 'next Monday')

cursor = limits.parse_cursor_summary({'billingCycleEnd': '2027-01-03T00:00:00.000Z',
                                      'individualUsage': {'plan': {'used': 1500, 'limit': 2000}, 'onDemand': {'used': 0, 'limit': None}}})
check(cursor == [{'label': 'Month', 'used_percent': 75.0, 'resets_at': '2027-01-03T00:00:00Z'}], 'cursor plan')

token = 'x.' + __import__('base64').urlsafe_b64encode(b'{"sub":"auth0|user_123"}').decode().rstrip('=') + '.y'
check(limits.jwt_claims(token)['sub'] == 'auth0|user_123', 'jwt claims')


def fails(error):
    def fetch(now):
        raise error
    return fetch


previous = {'id': 'claude', 'status': 'ok', 'plan': 'max', 'windows': claude, 'fetched_at': '2026-12-11T11:50:00Z', 'checked_at': '2026-12-11T11:50:00Z'}
stale = limits.refresh('claude', previous, NOW, fails(limits.Stale('rate limited')))
check(stale['status'] == 'stale' and stale['windows'] == claude and stale['fetched_at'] == '2026-12-11T11:50:00Z', 'stale keeps last numbers')
check(limits.refresh('claude', None, NOW, fails(limits.Stale('x')))['status'] == 'error', 'stale without history is an error')
check(limits.refresh('claude', previous, NOW, fails(limits.Missing('x')))['status'] == 'missing', 'missing')
check(limits.refresh('claude', None, NOW, fails(KeyError('boom')))['status'] == 'error', 'unexpected errors never escape')
fresh = limits.refresh('claude', None, NOW, lambda now: {'plan': 'pro', 'windows': claude})
check(fresh['status'] == 'ok' and fresh['fetched_at'] == '2026-12-11T12:00:00Z', 'ok')

check(not limits.due(previous, 'claude', 60, limits.parse_time('2026-12-11T11:51:00Z')), 'claude waits at least two minutes')
check(limits.due(previous, 'claude', 60, limits.parse_time('2026-12-11T11:52:00Z')), 'claude due after two minutes')
check(not limits.due({**previous, 'status': 'error'}, 'claude', 60, limits.parse_time('2026-12-11T11:51:00Z')), 'errors wait out the minimum too')
check(limits.due(None, 'claude', 600, NOW), 'first run asks')

with tempfile.TemporaryDirectory() as home:
    os.environ['XDG_CACHE_HOME'] = os.path.join(home, 'cache')
    os.environ['XDG_CONFIG_HOME'] = os.path.join(home, 'config')
    os.makedirs(os.path.join(home, 'config', 'nublet'))
    with open(limits.config_path(), 'w') as f:
        json.dump({'interval': 10, 'providers': {'claude': False, 'cursor': True, 'bogus': True, 'codex': 'yes'}}, f)
    config = limits.load_config()
    check(config['interval'] == 60, 'interval floor')
    check(config['providers']['claude'] is False and config['providers']['cursor'] is True, 'provider toggles')
    check(config['providers']['codex'] is True and 'bogus' not in config['providers'], 'ignores bad config')

    limits.FETCHERS = {
        'claude': fails(limits.Missing('x')),
        'codex': lambda now: {'windows': [limits.window('5h', 10, now + 60)], 'plan': None},
        'gemini': fails(limits.Missing('x')),
        'copilot': fails(limits.Missing('x')),
        'cursor': fails(limits.Stale('down')),
        'openrouter': fails(limits.Missing('x')),
    }
    document = limits.run(now=NOW)
    check([p['id'] for p in document['providers']] == ['codex', 'gemini', 'copilot', 'cursor', 'openrouter'], 'disabled providers are left out')
    check(os.stat(limits.cache_path()).st_mode & 0o777 == 0o600, 'cache is private')
    with open(limits.cache_path()) as f:
        written = json.load(f)
    check(written['version'] == 1 and written['providers'][0]['status'] == 'ok', 'cache written')
    check(not [n for n in os.listdir(os.path.dirname(limits.cache_path())) if n.startswith('.limits-')], 'no temp files left')

print('limits daemon: all tests passed')
sys.exit(0)
