#!/usr/bin/env python3
"""Reads how much of each AI tool's usage limit is spent and writes it to one cache file.

Nublet's Limits tab, and any other desktop's widget, reads only that file. Run it from the
systemd user timer that Nublet's settings install, or by hand with --print.
"""

import argparse
import base64
import datetime as dt
import glob
import json
import os
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request

CACHE_VERSION = 1
USER_AGENT = "nublet-limits/1"
HTTP_TIMEOUT = 15

DEFAULT_CONFIG = {
    "interval": 120,
    "providers": {
        "claude": True,
        "codex": True,
        "gemini": True,
        "copilot": True,
        "cursor": False,
        "openrouter": True,
    },
}

MIN_INTERVAL = {
    "claude": 120,
    "codex": 30,
    "gemini": 300,
    "copilot": 300,
    "cursor": 300,
    "openrouter": 120,
}

NAMES = {
    "claude": "Claude",
    "codex": "Codex",
    "gemini": "Gemini",
    "copilot": "Copilot",
    "cursor": "Cursor",
    "openrouter": "OpenRouter",
}

GH_FALLBACKS = ["/home/linuxbrew/.linuxbrew/bin/gh", "/usr/local/bin/gh", os.path.expanduser("~/.local/bin/gh")]


class Missing(Exception):
    pass


class Stale(Exception):
    pass


def xdg(name, fallback):
    return os.environ.get(name) or os.path.expanduser(fallback)


def cache_path():
    return os.path.join(xdg("XDG_CACHE_HOME", "~/.cache"), "nublet", "limits.json")


def config_path():
    return os.path.join(xdg("XDG_CONFIG_HOME", "~/.config"), "nublet", "limits.json")


def openrouter_key_path():
    return os.path.join(xdg("XDG_CONFIG_HOME", "~/.config"), "nublet", "openrouter.key")


def load_config(path=None):
    config = json.loads(json.dumps(DEFAULT_CONFIG))
    try:
        with open(path or config_path(), encoding="utf-8") as f:
            raw = json.load(f)
    except (OSError, ValueError):
        return config
    if isinstance(raw.get("interval"), (int, float)):
        config["interval"] = max(60, int(raw["interval"]))
    for key, value in (raw.get("providers") or {}).items():
        if key in config["providers"] and isinstance(value, bool):
            config["providers"][key] = value
    return config


def iso(epoch):
    if epoch is None:
        return None
    return dt.datetime.fromtimestamp(epoch, dt.timezone.utc).isoformat(timespec="seconds").replace("+00:00", "Z")


def parse_time(value, base=None):
    if value is None or value == "":
        return None
    if isinstance(value, bool):
        return None
    if isinstance(value, (int, float)):
        number = float(value)
        return number / 1000 if number > 10_000_000_000 else number
    text = str(value).strip()
    if len(text) == 10 and text[4] == "-" and text[7] == "-":
        text += "T00:00:00Z"
    try:
        parsed = dt.datetime.fromisoformat(text.replace("Z", "+00:00"))
    except ValueError:
        return None
    if parsed.tzinfo is None:
        parsed = parsed.replace(tzinfo=dt.timezone.utc)
    return parsed.timestamp()


def window(label, used_percent, resets_at=None):
    used = max(0.0, min(100.0, float(used_percent)))
    return {"label": label, "used_percent": round(used, 1), "resets_at": iso(resets_at)}


def minutes_label(minutes):
    if minutes is None:
        return "Limit"
    minutes = int(round(minutes))
    if 295 <= minutes <= 305:
        return "5h"
    if 10070 <= minutes <= 10090:
        return "Week"
    if minutes % 1440 == 0:
        return f"{minutes // 1440}d"
    if minutes % 60 == 0 or minutes > 60:
        return f"{round(minutes / 60)}h"
    return f"{minutes}m"


def http_json(url, headers=None, data=None, method=None):
    body = json.dumps(data).encode() if data is not None else None
    request = urllib.request.Request(url, data=body, method=method or ("POST" if body is not None else "GET"))
    request.add_header("User-Agent", USER_AGENT)
    request.add_header("Accept", "application/json")
    if body is not None:
        request.add_header("Content-Type", "application/json")
    for key, value in (headers or {}).items():
        request.add_header(key, value)
    try:
        with urllib.request.urlopen(request, timeout=HTTP_TIMEOUT) as response:
            return json.loads(response.read().decode("utf-8"))
    except urllib.error.HTTPError as e:
        if e.code == 429:
            raise Stale("rate limited by the provider, showing the last numbers") from None
        if e.code in (401, 403):
            raise Stale(f"sign-in was refused (HTTP {e.code})") from None
        raise Stale(f"HTTP {e.code}") from None
    except (urllib.error.URLError, TimeoutError, OSError) as e:
        raise Stale(f"couldn't reach the provider: {getattr(e, 'reason', e)}") from None
    except ValueError:
        raise Stale("the provider sent something that isn't JSON") from None


def read_json_file(path):
    try:
        with open(path, encoding="utf-8") as f:
            return json.load(f)
    except FileNotFoundError:
        raise Missing(f"{path} not found") from None
    except (OSError, ValueError) as e:
        raise Stale(f"couldn't read {path}: {e}") from None


def jwt_claims(token):
    try:
        payload = token.split(".")[1]
        payload += "=" * (-len(payload) % 4)
        return json.loads(base64.urlsafe_b64decode(payload))
    except (IndexError, ValueError):
        return {}


def parse_claude_usage(payload):
    source = payload.get("usage") if isinstance(payload.get("usage"), dict) else payload
    windows = []
    for key, label in (("five_hour", "5h"), ("seven_day", "Week"), ("seven_day_opus", "Opus week"), ("seven_day_sonnet", "Sonnet week")):
        limit = source.get(key)
        if not isinstance(limit, dict) or not isinstance(limit.get("utilization"), (int, float)):
            continue
        windows.append(window(label, limit["utilization"], parse_time(limit.get("resets_at"))))
    if not windows:
        raise Stale("the usage answer had no limits in it")
    return windows


def fetch_claude(now):
    base = os.environ.get("CLAUDE_CONFIG_DIR") or os.path.expanduser("~/.claude")
    path = next((p for p in (os.path.join(base, ".credentials.json"), os.path.join(base, "credentials.json")) if os.path.exists(p)), None)
    if not path:
        raise Missing("Claude Code is not signed in")
    oauth = read_json_file(path).get("claudeAiOauth") or {}
    token = oauth.get("accessToken")
    if not token:
        raise Missing("Claude Code is signed in with an API key, which has no plan limits")
    expires = parse_time(oauth.get("expiresAt"))
    if expires and expires < now:
        raise Stale("sign-in expired; it renews the next time you use Claude Code")
    payload = http_json("https://api.anthropic.com/api/oauth/usage", {
        "Authorization": f"Bearer {token}",
        "anthropic-beta": "oauth-2025-04-20",
    })
    return {"plan": oauth.get("subscriptionType"), "windows": parse_claude_usage(payload)}


def codex_window(limit, event_time, now):
    if not isinstance(limit, dict) or not isinstance(limit.get("used_percent"), (int, float)):
        return None
    minutes = limit.get("window_minutes") or limit.get("window_duration_mins")
    if minutes is None and limit.get("limit_window_seconds"):
        minutes = limit["limit_window_seconds"] / 60
    resets = parse_time(limit.get("resets_at") or limit.get("reset_at"))
    if resets is None and isinstance(limit.get("resets_in_seconds"), (int, float)) and event_time:
        resets = event_time + limit["resets_in_seconds"]
    label = minutes_label(minutes)
    if resets is not None and resets <= now:
        return window(label, 0, None)
    return window(label, limit["used_percent"], resets)


def parse_codex_line(line, now):
    try:
        event = json.loads(line)
    except ValueError:
        return None
    payload = event.get("payload") if isinstance(event, dict) else None
    if not isinstance(payload, dict) or payload.get("type") != "token_count":
        return None
    limits = payload.get("rate_limits")
    if not isinstance(limits, dict):
        return None
    event_time = parse_time(event.get("timestamp"))
    windows = [w for w in (codex_window(limits.get("primary"), event_time, now), codex_window(limits.get("secondary"), event_time, now)) if w]
    return {"windows": windows, "plan": limits.get("plan_type")} if windows else None


def tail_lines(path, size=512 * 1024):
    with open(path, "rb") as f:
        f.seek(0, os.SEEK_END)
        end = f.tell()
        f.seek(max(0, end - size))
        chunk = f.read().decode("utf-8", errors="replace")
    lines = chunk.splitlines()
    return lines[1:] if end > size else lines


def fetch_codex(now):
    home = os.environ.get("CODEX_HOME") or os.path.expanduser("~/.codex")
    files = glob.glob(os.path.join(home, "sessions", "**", "rollout-*.jsonl"), recursive=True)
    if not files:
        raise Missing("no Codex sessions yet")
    for path in sorted(files, key=os.path.getmtime, reverse=True)[:5]:
        try:
            lines = tail_lines(path)
        except OSError:
            continue
        for line in reversed(lines):
            found = parse_codex_line(line, now)
            if found:
                return {"plan": found["plan"], "windows": found["windows"], "fetched_at": iso(os.path.getmtime(path))}
    raise Stale("no rate limits in your recent Codex sessions yet")


def parse_gemini_quota(payload):
    buckets = payload.get("buckets")
    if not isinstance(buckets, list):
        buckets = next((v for v in payload.values() if isinstance(v, list)), [])
    groups = {}
    for bucket in buckets:
        if not isinstance(bucket, dict) or not isinstance(bucket.get("remainingFraction"), (int, float)):
            continue
        model = str(bucket.get("modelId", "")).lower()
        group = "Pro" if "pro" in model else "Flash" if "flash" in model else None
        if not group:
            continue
        used = (1 - bucket["remainingFraction"]) * 100
        resets = parse_time(bucket.get("resetTime"))
        if group not in groups or used > groups[group][0]:
            groups[group] = (used, resets)
    windows = [window(name, *groups[name]) for name in ("Pro", "Flash") if name in groups]
    if not windows:
        raise Stale("the quota answer had no Gemini models in it")
    return windows


def fetch_gemini(now):
    creds = read_json_file(os.path.expanduser("~/.gemini/oauth_creds.json"))
    token = creds.get("access_token")
    if not token:
        raise Missing("Gemini CLI is not signed in with Google")
    expires = parse_time(creds.get("expiry_date"))
    if expires and expires < now:
        raise Stale("sign-in expired; it renews the next time you use Gemini CLI")
    headers = {"Authorization": f"Bearer {token}"}
    assist = http_json("https://cloudcode-pa.googleapis.com/v1internal:loadCodeAssist", headers,
                       {"metadata": {"ideType": "GEMINI_CLI", "pluginType": "GEMINI"}})
    project = assist.get("cloudaicompanionProject")
    if isinstance(project, dict):
        project = project.get("id")
    quota = http_json("https://cloudcode-pa.googleapis.com/v1internal:retrieveUserQuota", headers,
                      {"project": project} if project else {})
    tier = (assist.get("currentTier") or {}).get("id")
    return {"plan": tier, "windows": parse_gemini_quota(quota)}


def parse_copilot(payload):
    snapshots = payload.get("quota_snapshots") or {}
    resets = parse_time(payload.get("quota_reset_date") or payload.get("quota_reset_date_utc"))
    windows = []
    for key, label in (("premium_interactions", "Premium"), ("chat", "Chat"), ("completions", "Completions")):
        snap = snapshots.get(key)
        if not isinstance(snap, dict) or snap.get("unlimited") or not isinstance(snap.get("percent_remaining"), (int, float)):
            continue
        windows.append(window(label, 100 - snap["percent_remaining"], resets))
    return windows


def fetch_copilot(now):
    gh = shutil.which("gh") or next((p for p in GH_FALLBACKS if os.access(p, os.X_OK)), None)
    if not gh:
        raise Missing("the GitHub CLI is not installed")
    try:
        result = subprocess.run([gh, "api", "copilot_internal/user"], capture_output=True, text=True, timeout=HTTP_TIMEOUT)
    except (OSError, subprocess.TimeoutExpired) as e:
        raise Stale(f"gh didn't answer: {e}") from None
    if result.returncode != 0:
        if "404" in result.stderr or "Not Found" in result.stderr:
            raise Missing("this GitHub account has no Copilot plan")
        if "auth login" in result.stderr:
            raise Missing("gh is not logged in")
        raise Stale(result.stderr.strip().splitlines()[-1] if result.stderr.strip() else "gh failed")
    try:
        payload = json.loads(result.stdout)
    except ValueError:
        raise Stale("gh sent something that isn't JSON") from None
    windows = parse_copilot(payload)
    if not windows:
        raise Missing("Copilot has no limited quota on this plan")
    return {"plan": payload.get("copilot_plan") or payload.get("access_type_sku"), "windows": windows}


def next_reset(kind, now):
    today = dt.datetime.fromtimestamp(now, dt.timezone.utc).replace(hour=0, minute=0, second=0, microsecond=0)
    if kind == "daily":
        return (today + dt.timedelta(days=1)).timestamp()
    if kind == "weekly":
        return (today + dt.timedelta(days=7 - today.weekday())).timestamp()
    if kind == "monthly":
        year, month = (today.year + 1, 1) if today.month == 12 else (today.year, today.month + 1)
        return today.replace(year=year, month=month, day=1).timestamp()
    return None


def parse_openrouter(payload, now):
    data = payload.get("data") or {}
    windows = []
    limit = data.get("limit")
    remaining = data.get("limit_remaining")
    if isinstance(limit, (int, float)) and limit > 0 and isinstance(remaining, (int, float)):
        kind = data.get("limit_reset")
        label = {"daily": "Day", "weekly": "Week", "monthly": "Month"}.get(kind, "Credit")
        windows.append(window(label, (limit - remaining) / limit * 100, next_reset(kind, now)))
    free = data.get("free_model_daily_requests")
    if isinstance(free, dict) and isinstance(free.get("limit"), (int, float)) and free["limit"] > 0 and isinstance(free.get("used"), (int, float)):
        windows.append(window("Free/day", free["used"] / free["limit"] * 100, next_reset("daily", now)))
    return windows


def fetch_openrouter(now):
    key = os.environ.get("OPENROUTER_API_KEY")
    if not key:
        try:
            with open(openrouter_key_path(), encoding="utf-8") as f:
                key = f.read().strip()
        except OSError:
            key = None
    if not key:
        raise Missing("no OpenRouter key saved")
    payload = http_json("https://openrouter.ai/api/v1/key", {"Authorization": f"Bearer {key}"})
    windows = parse_openrouter(payload, now)
    if not windows:
        raise Missing("this OpenRouter key has no spending limit")
    return {"plan": "free" if (payload.get("data") or {}).get("is_free_tier") else None, "windows": windows}


def parse_cursor_summary(payload):
    plan = ((payload.get("individualUsage") or {}).get("plan")) or {}
    percent = None
    if isinstance(plan.get("used"), (int, float)) and isinstance(plan.get("limit"), (int, float)) and plan["limit"] > 0:
        percent = plan["used"] / plan["limit"] * 100
    elif isinstance(plan.get("totalPercentUsed"), (int, float)):
        percent = plan["totalPercentUsed"]
    if percent is None:
        raise Stale("Cursor's usage answer changed shape")
    windows = [window("Month", percent, parse_time(payload.get("billingCycleEnd")))]
    demand = (payload.get("individualUsage") or {}).get("onDemand") or {}
    if isinstance(demand.get("used"), (int, float)) and isinstance(demand.get("limit"), (int, float)) and demand["limit"] > 0:
        windows.append(window("On-demand", demand["used"] / demand["limit"] * 100, parse_time(payload.get("billingCycleEnd"))))
    return windows


def cursor_token():
    path = os.path.join(xdg("XDG_CONFIG_HOME", "~/.config"), "Cursor", "User", "globalStorage", "state.vscdb")
    if not os.path.exists(path):
        raise Missing("Cursor is not installed")
    try:
        with sqlite3.connect(f"file:{path}?mode=ro", uri=True, timeout=2) as db:
            row = db.execute("SELECT value FROM ItemTable WHERE key = 'cursorAuth/accessToken'").fetchone()
    except sqlite3.Error as e:
        raise Stale(f"couldn't read Cursor's sign-in: {e}") from None
    if not row or not row[0]:
        raise Missing("Cursor is not signed in")
    return row[0].strip().strip('"')


def fetch_cursor(now):
    token = cursor_token()
    user = str(jwt_claims(token).get("sub", "")).split("|")[-1]
    if not user:
        raise Stale("Cursor's sign-in token has no user in it")
    payload = http_json("https://cursor.com/api/usage-summary", {"Cookie": f"WorkosCursorSessionToken={user}%3A%3A{token}"})
    return {"plan": payload.get("membershipType"), "windows": parse_cursor_summary(payload)}


FETCHERS = {
    "claude": fetch_claude,
    "codex": fetch_codex,
    "gemini": fetch_gemini,
    "copilot": fetch_copilot,
    "cursor": fetch_cursor,
    "openrouter": fetch_openrouter,
}


def load_cache(path):
    try:
        with open(path, encoding="utf-8") as f:
            cache = json.load(f)
    except (OSError, ValueError):
        return {}
    return {p.get("id"): p for p in cache.get("providers", []) if isinstance(p, dict)}


def due(previous, provider_id, interval, now):
    if not previous:
        return True
    checked = parse_time(previous.get("checked_at"))
    return checked is None or now - checked >= max(interval, MIN_INTERVAL[provider_id]) - 5


def refresh(provider_id, previous, now, fetcher=None):
    entry = {"id": provider_id, "name": NAMES[provider_id], "checked_at": iso(now)}
    try:
        result = (fetcher or FETCHERS[provider_id])(now)
    except Missing as e:
        return {**entry, "status": "missing", "plan": None, "windows": [], "fetched_at": None, "error": str(e)}
    except Stale as e:
        if previous and previous.get("windows"):
            return {**entry, "status": "stale", "plan": previous.get("plan"), "windows": previous["windows"],
                    "fetched_at": previous.get("fetched_at"), "error": str(e)}
        return {**entry, "status": "error", "plan": None, "windows": [], "fetched_at": None, "error": str(e)}
    except Exception as e:
        return {**entry, "status": "error", "plan": None, "windows": [], "fetched_at": None, "error": f"{type(e).__name__}: {e}"}
    return {**entry, "status": "ok", "plan": result.get("plan"), "windows": result["windows"],
            "fetched_at": result.get("fetched_at") or iso(now), "error": None}


def write_atomic(path, document):
    directory = os.path.dirname(path)
    os.makedirs(directory, mode=0o700, exist_ok=True)
    fd, temp = tempfile.mkstemp(prefix=".limits-", suffix=".json", dir=directory)
    try:
        with os.fdopen(fd, "w", encoding="utf-8") as f:
            json.dump(document, f, indent=2)
            f.write("\n")
        os.chmod(temp, 0o600)
        os.replace(temp, path)
    except BaseException:
        if os.path.exists(temp):
            os.unlink(temp)
        raise


def run(force=False, only=None, now=None):
    now = now if now is not None else time.time()
    config = load_config()
    path = cache_path()
    previous = load_cache(path)
    providers = []
    for provider_id in FETCHERS:
        if only and provider_id not in only:
            if provider_id in previous:
                providers.append(previous[provider_id])
            continue
        if not config["providers"].get(provider_id):
            continue
        old = previous.get(provider_id)
        if not force and not due(old, provider_id, config["interval"], now):
            providers.append(old)
            continue
        providers.append(refresh(provider_id, old, now))
    document = {"version": CACHE_VERSION, "updated_at": iso(now), "interval": config["interval"], "providers": providers}
    write_atomic(path, document)
    return document


def main(argv=None):
    parser = argparse.ArgumentParser(description="Write AI usage limits to Nublet's cache.")
    parser.add_argument("--force", action="store_true", help="fetch every provider now, ignoring the interval")
    parser.add_argument("--only", action="append", choices=sorted(FETCHERS), help="fetch just this provider")
    parser.add_argument("--print", action="store_true", help="print the cache after writing it")
    args = parser.parse_args(argv)
    document = run(force=args.force or bool(args.only), only=set(args.only or ()))
    if args.print:
        json.dump(document, sys.stdout, indent=2)
        sys.stdout.write("\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
