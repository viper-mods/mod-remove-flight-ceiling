#!/usr/bin/env sh
# Rebuilds aircraft_hud.gfx from Main.hx (needs Haxe 4 + python3).
# Uncompressed AS3, 1920x1080, embedded DejaVu Sans Bold.
set -eu
cd "$(dirname "$0")"
haxe -cp . -main Main -swf aircraft_hud.swf -swf-version 10 -D swf-header=1920:1080:60:000000 -D no-swf-compress \
  -D swf-script-timeout=5 --macro 'addGlobalMetadata("flash.Boot", "@:build(HudBuild.rootFields())", false)' "$@"
python3 -I ../../../../crates/viper/menu/swf2gfx.py aircraft_hud.swf aircraft_hud.gfx
rm -f aircraft_hud.swf
printf 'aircraft_hud.gfx: %s bytes, header %s\n' "$(wc -c < aircraft_hud.gfx | tr -d ' ')" "$(head -c 3 aircraft_hud.gfx)"
