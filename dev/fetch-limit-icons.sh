#!/bin/sh
set -u

dir="${XDG_DATA_HOME:-$HOME/.local/share}/nublet/icons"
mkdir -p "$dir"

for pair in claude:claude codex:openai gemini:googlegemini copilot:githubcopilot cursor:cursor openrouter:openrouter; do
    id=${pair%%:*}
    slug=${pair#*:}
    tmp=$(mktemp)
    if curl -fsSL "https://cdn.simpleicons.org/$slug/white" -o "$tmp" && grep -q '<svg' "$tmp" && ! grep -qi '<script' "$tmp"; then
        mv "$tmp" "$dir/$id-symbolic.svg"
        echo "$id: saved"
    else
        rm -f "$tmp"
        echo "$id: not found on simpleicons.org, the tab keeps its letter mark"
    fi
done

echo "Icons are in $dir. Turn the Limits tab off and on, or log out and back in, to see them."
