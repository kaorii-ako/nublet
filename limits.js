import Cairo from 'cairo';
import Clutter from 'gi://Clutter';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Pango from 'gi://Pango';
import St from 'gi://St';

import {MARKS, accessibleText, crossings, detailLine, formatAgo, levelFor, parseCache, summaryLine, visibleProviders} from './limitsParse.js';

Gio._promisify(Gio.File.prototype, 'load_contents_async');

const RING = 64;
const STROKE = 5;
const GAP = 3;
const PER_ROW = 3;
const TICK_SECONDS = 30;
const ALERT_SECONDS = 8;
const STALE_SERVICE_MS = 10 * 60 * 1000;

const COLORS = {
    ok: [1, 1, 1, 0.9],
    warn: [1, 0.702, 0.251, 1],
    critical: [1, 0.373, 0.341, 1],
    track: [1, 1, 1, 0.1],
    none: [1, 1, 1, 0.3],
};

const EMPTY_NO_SERVICE = 'Turn on AI limits in Nublet settings to fill this tab.';
const EMPTY_NO_TOOLS = 'No AI tools signed in yet. Nublet reads Claude Code, Codex, Gemini CLI, Copilot through gh, Cursor and OpenRouter.';

function cacheFile() {
    return Gio.File.new_for_path(GLib.build_filenamev([GLib.get_user_cache_dir(), 'nublet', 'limits.json']));
}

function providerIcon(id) {
    const path = GLib.build_filenamev([GLib.get_user_data_dir(), 'nublet', 'icons', `${id}-symbolic.svg`]);
    return GLib.file_test(path, GLib.FileTest.EXISTS) ? Gio.FileIcon.new(Gio.File.new_for_path(path)) : null;
}

class RingTile {
    constructor(id) {
        this._rings = [];
        this._hovered = false;
        this._summary = '';
        this._detail = '';

        this.actor = new St.BoxLayout({
            style_class: 'nublet-card nublet-limit-tile',
            vertical: true,
            x_expand: true,
            reactive: true,
            track_hover: true,
            can_focus: true,
        });

        const stack = new St.Widget({layout_manager: new Clutter.BinLayout(), x_align: Clutter.ActorAlign.CENTER, width: RING, height: RING});
        this._drawing = new St.DrawingArea({width: RING, height: RING});
        this._drawing.connect('repaint', area => this._paint(area));
        stack.add_child(this._drawing);
        const gicon = providerIcon(id);
        stack.add_child(gicon
            ? new St.Icon({gicon, icon_size: 22, style_class: 'nublet-limit-icon', x_align: Clutter.ActorAlign.CENTER, y_align: Clutter.ActorAlign.CENTER})
            : new St.Label({text: MARKS[id] ?? '?', style_class: 'nublet-limit-mark', x_align: Clutter.ActorAlign.CENTER, y_align: Clutter.ActorAlign.CENTER}));
        this.actor.add_child(stack);

        this._name = new St.Label({style_class: 'nublet-limit-name', x_align: Clutter.ActorAlign.CENTER});
        this._line = new St.Label({style_class: 'nublet-dim nublet-small nublet-limit-line', x_align: Clutter.ActorAlign.CENTER});
        this._line.clutter_text.ellipsize = Pango.EllipsizeMode.END;
        this.actor.add_child(this._name);
        this.actor.add_child(this._line);

        this.actor.connect('notify::hover', () => {
            this._hovered = this.actor.hover;
            this._syncLine();
        });
        this.actor.connect('key-focus-in', () => {
            this._hovered = true;
            this._syncLine();
        });
        this.actor.connect('key-focus-out', () => {
            this._hovered = this.actor.hover;
            this._syncLine();
        });
    }

    update(provider, now, warn, critical) {
        const dim = provider.status === 'stale';
        const broken = provider.status === 'error';
        const [inner, outer] = provider.windows.length === 1 ? [null, provider.windows[0]] : provider.windows;
        this._rings = [outer, inner].map((w, index) => ({
            outer: index === 0,
            percent: broken ? null : w?.percent ?? null,
            level: broken ? 'none' : levelFor(w?.percent, warn, critical),
            dim,
            hidden: !w && !broken && index === 1 && provider.windows.length === 1,
        }));
        this._name.text = provider.name;
        this._summary = summaryLine(provider);
        this._detail = detailLine(provider, now);
        this.actor.accessible_name = accessibleText(provider, now);
        this.actor.opacity = dim ? 190 : 255;
        this._syncLine();
        this._drawing.queue_repaint();
    }

    _syncLine() {
        this._line.text = this._hovered ? this._detail : this._summary;
    }

    _paint(area) {
        const cr = area.get_context();
        const center = RING / 2;
        cr.setLineWidth(STROKE);
        cr.setLineCap(Cairo.LineCap.ROUND);
        const start = -Math.PI / 2;
        for (const ring of this._rings) {
            if (ring.hidden)
                continue;
            const radius = ring.outer ? center - STROKE / 2 - 1 : center - STROKE * 1.5 - GAP - 1;
            if (ring.percent === null) {
                cr.setDash([3, 4], 0);
                cr.setSourceRGBA(...COLORS.none);
                cr.arc(center, center, radius, 0, 2 * Math.PI);
                cr.stroke();
                cr.setDash([], 0);
                continue;
            }
            cr.setSourceRGBA(...COLORS.track);
            cr.arc(center, center, radius, 0, 2 * Math.PI);
            cr.stroke();
            if (ring.percent <= 0)
                continue;
            const [r, g, b, a] = COLORS[ring.level] ?? COLORS.ok;
            cr.setSourceRGBA(r, g, b, ring.dim ? a * 0.6 : a);
            cr.arc(center, center, radius, start, start + 2 * Math.PI * Math.min(1, ring.percent / 100));
            cr.stroke();
        }
        cr.$dispose();
    }

    destroy() {
        this.actor.destroy();
    }
}

export class LimitsView {
    static id = 'limits';
    static title = 'Limits';
    static icon = 'content-loading-symbolic';

    constructor(host) {
        this.title = LimitsView.title;
        this.icon = LimitsView.icon;
        this._host = host;
        this._cancellable = new Gio.Cancellable();
        this._file = cacheFile();
        this._text = null;
        this._cache = null;
        this._tiles = new Map();
        this._order = '';
        this._tickId = 0;
        this._loadId = 0;

        this.actor = new St.BoxLayout({style_class: 'nublet-grid nublet-limits', vertical: true, x_expand: true});
        this._grid = new St.BoxLayout({style_class: 'nublet-grid', vertical: true, x_expand: true});
        this._empty = new St.Label({style_class: 'nublet-empty', visible: false});
        this._empty.clutter_text.line_wrap = true;
        this._footer = new St.Label({style_class: 'nublet-dim nublet-small nublet-limits-footer', x_align: Clutter.ActorAlign.CENTER, visible: false});
        this.actor.add_child(this._grid);
        this.actor.add_child(this._empty);
        this.actor.add_child(this._footer);

        const dir = this._file.get_parent();
        GLib.mkdir_with_parents(dir.get_path(), 0o700);
        this._monitor = dir.monitor_directory(Gio.FileMonitorFlags.WATCH_MOVES, this._cancellable);
        this._monitor.connect('changed', (monitor, file, other) => {
            const name = this._file.get_basename();
            if (file?.get_basename() === name || other?.get_basename() === name)
                this._scheduleLoad();
        });

        host.settings.connectObject(
            'changed::limits-warn', () => this._render(),
            'changed::limits-critical', () => this._render(),
            this);

        this._load();
    }

    _thresholds() {
        const warn = this._host.settings.get_int('limits-warn');
        const critical = Math.max(warn + 1, this._host.settings.get_int('limits-critical'));
        return [warn, critical];
    }

    _scheduleLoad() {
        if (this._loadId)
            return;
        this._loadId = GLib.timeout_add(GLib.PRIORITY_DEFAULT, 150, () => {
            this._loadId = 0;
            this._load();
            return GLib.SOURCE_REMOVE;
        });
    }

    async _load() {
        let text = null;
        try {
            const [bytes] = await this._file.load_contents_async(this._cancellable);
            text = new TextDecoder().decode(bytes);
        } catch (e) {
            if (e.matches?.(Gio.IOErrorEnum, Gio.IOErrorEnum.CANCELLED))
                return;
            if (!e.matches?.(Gio.IOErrorEnum, Gio.IOErrorEnum.NOT_FOUND))
                logError(e, 'Nublet: limits');
        }
        if (this._cancellable.is_cancelled())
            return;
        const previous = this._cache;
        this._text = text;
        this._cache = text === null ? null : parseCache(text, Date.now());
        this._announce(previous, this._cache);
        this._render();
    }

    _announce(previous, next) {
        const [, critical] = this._thresholds();
        const found = crossings(previous, next, critical).sort((a, b) => b.percent - a.percent)[0];
        if (!found)
            return;
        this._host.setActivity(LimitsView.id, {
            priority: 55,
            icon: 'dialog-warning-symbolic',
            iconClass: 'nublet-state-error',
            text: `${found.name} · ${found.label} at ${found.percent}%`,
            key: `${found.id}:${found.label}:${found.percent}`,
            pop: true,
            until: Date.now() + ALERT_SECONDS * 1000,
        });
    }

    _render() {
        const now = Date.now();
        if (this._text !== null)
            this._cache = parseCache(this._text, now) ?? this._cache;
        const providers = visibleProviders(this._cache);
        const order = providers.map(p => p.id).join();
        if (order !== this._order)
            this._rebuild(providers);

        const [warn, critical] = this._thresholds();
        for (const provider of providers)
            this._tiles.get(provider.id).update(provider, now, warn, critical);

        this._empty.visible = !providers.length;
        this._empty.text = this._cache ? EMPTY_NO_TOOLS : EMPTY_NO_SERVICE;

        const updated = this._cache?.updatedAt ?? null;
        this._footer.visible = updated !== null;
        if (updated !== null) {
            this._footer.text = now - updated > STALE_SERVICE_MS
                ? `Last checked ${formatAgo(now - updated)}. Is the limits service still on?`
                : `Checked ${formatAgo(now - updated)}`;
        }
        this._host.relayout();
    }

    _rebuild(providers) {
        this._grid.destroy_all_children();
        this._tiles.clear();
        this._order = providers.map(p => p.id).join();
        for (let i = 0; i < providers.length; i += PER_ROW) {
            const row = new St.BoxLayout({style_class: 'nublet-grid-row', x_expand: true});
            row.layout_manager.homogeneous = true;
            for (const provider of providers.slice(i, i + PER_ROW)) {
                const tile = new RingTile(provider.id);
                this._tiles.set(provider.id, tile);
                row.add_child(tile.actor);
            }
            for (let pad = providers.slice(i, i + PER_ROW).length; pad < PER_ROW; pad++)
                row.add_child(new St.Widget({x_expand: true}));
            this._grid.add_child(row);
        }
    }

    setActive(active) {
        if (active && !this._tickId) {
            this._render();
            this._tickId = GLib.timeout_add_seconds(GLib.PRIORITY_DEFAULT, TICK_SECONDS, () => {
                this._render();
                return GLib.SOURCE_CONTINUE;
            });
        } else if (!active && this._tickId) {
            GLib.source_remove(this._tickId);
            this._tickId = 0;
        }
    }

    destroy() {
        this.setActive(false);
        if (this._loadId) {
            GLib.source_remove(this._loadId);
            this._loadId = 0;
        }
        this._cancellable.cancel();
        this._monitor.cancel();
        this._monitor = null;
        this._host.settings.disconnectObject(this);
        this._host.setActivity(LimitsView.id, null);
        this._tiles.clear();
        this.actor.destroy();
    }
}
