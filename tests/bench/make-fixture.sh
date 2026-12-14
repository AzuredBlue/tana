#!/usr/bin/env bash
# Builds a fake library for scripted benchmark runs. No network, no
# real files: every episode is an empty .mkv whose name the scanner parses.
#
#   tests/bench/make-fixture.sh DIR [--fresh]
#
# DIR becomes TANA_ROOT: DIR/config/user.json, DIR/cache/cache.json (fresh, no sync due), DIR/Anime/<categories>/<show>/<episodes>.
# --fresh: no user.json at all (the onboarding flow).
set -euo pipefail

root=${1:?usage: make-fixture.sh DIR [--fresh]}
fresh=${2:-}
lib="$root/Anime"

mkdir "$root"
mkdir -p "$root/config" "$root/cache" "$lib"

# episodes DIR GROUP SHOW FIRST LAST
episodes() {
    local dir=$1 group=$2 show=$3 first=$4 last=$5 n
    mkdir -p "$dir"
    for ((n = first; n <= last; n++)); do
        : >"$dir/[$group] $show - $(printf '%02d' "$n") (1080p) [$(printf '%08X' $((n * 2654435761 % 4294967295)))].mkv"
    done
}

episodes "$lib/Seasonal/Sousou no Frieren"        SubsPlease "Sousou no Frieren" 1 5
episodes "$lib/Seasonal/Dandadan"                 SubsPlease "Dandadan" 1 3
episodes "$lib/Seasonal/Fall 2025/Kaiju No. 8"    Erai-raws  "Kaiju No. 8" 1 3
episodes "$lib/Non seasonal/Cowboy Bebop"         Judas      "Cowboy Bebop" 1 4
episodes "$lib/Non seasonal/Mushishi"             Judas      "Mushishi" 1 2
mkdir -p "$lib/Movies/Kimi no Na wa" "$lib/Movies/Perfect Blue"
: >"$lib/Movies/Kimi no Na wa/[Judas] Kimi no Na wa (1080p) [A1B2C3D4].mkv"
: >"$lib/Movies/Perfect Blue/Perfect Blue (1998) [1080p].mkv"

if [[ $fresh != --fresh ]]; then
    # A non-empty anilist_user: onboarding is skipped, and the offline engine never asks AniList.
    printf '{"settings":{"library_dirs":["%s"],"anilist_user":"fixture-user"}}\n' "$lib" >"$root/config/user.json"
    # A fresh cache for that user: no sync is due, so a launch takes the common "nothing due" path.
    # It goes stale after the sync interval (settings.sync_minutes), so measurement runs should
    # still set TANA_OFFLINE=1 (bench-launch.py does) and regenerate the fixture when reused.
    now=$(date +%s)
    printf '{"list_user":"fixture-user","list_synced_at":%s,"list_full_at":%s,"media_refreshed_at":%s}\n' \
        "$now" "$now" "$now" >"$root/cache/cache.json"
fi
echo "$root"
