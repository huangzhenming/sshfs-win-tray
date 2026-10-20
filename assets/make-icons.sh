#!/bin/sh
# Regenerates the icon files from icon.png. Needs ImageMagick; only run it
# when the artwork changes (the generated files are committed).
#   assets/icon.ico         exe / window icon (16..256 px)
#   assets/tray-{1,2,3}.ico tray icon + status dot: connecting, connected, error
set -e
cd "$(dirname "$0")"

ico() { # ico <out.ico> "<sizes>" [dot colour]
    out=$1; sizes=$2; dot=$3; files=""
    for s in $sizes; do
        f=$(mktemp --suffix=.png)
        # Thicken the line art for small sizes so strokes stay about 1.5 px wide.
        k=$((240 / s - 1)); [ $k -lt 1 ] && k=0
        convert icon.png -channel RGB -morphology Erode Disk:$k +channel \
            -filter Lanczos -resize ${s}x${s} PNG32:"$f"
        if [ -n "$dot" ]; then
            r=$((s * 22 / 100)); c=$((s - r - 1)); w=$(( (s + 15) / 16 ))
            convert "$f" -fill "$dot" -stroke white -strokewidth $w \
                -draw "circle $c,$c $c,$((c - r))" PNG32:"$f"
        fi
        files="$files $f"
    done
    convert $files -define icon:format=png "$out"
    rm -f $files
}

# Tray icons are only shown small (16 px at 100% .. 48 px at 300% scaling).
TRAY="16 20 24 32 40 48"
ico icon.ico "$TRAY 64 256"
ico tray-1.ico "$TRAY" "#d29922"
ico tray-2.ico "$TRAY" "#2da44e"
ico tray-3.ico "$TRAY" "#cf222e"
