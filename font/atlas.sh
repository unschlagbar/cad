#!/bin/sh
# Builds harness.arfont: Inter Medium for text and Lucide icons, in one MSDF atlas.
# Usage: atlas.sh <msdf-atlas-gen> <Inter-Medium.ttf> <lucide.ttf>
# Sources: github.com/Chlumsky/msdf-atlas-gen (v1.4), github.com/rsms/inter (v4.1,
# extras/ttf), github.com/lucide-icons/lucide (lucide-font release).
# 40 px per em with a range of 8 gives 2 screen pixels of range at 11 px text.
# Icon code points are from codepoints.json of the Lucide font release;
# src/ui/icons.rs names the ones the app uses.
set -e
cd "$(dirname "$0")"
"$1" \
    -font "$2" -charset text.charset -fontname "Inter Medium" \
    -and -font "$3" -charset icons.charset -fontname "Icons" \
    -type msdf -size 40 -pxrange 8 -pots -format png -arfont harness.arfont
