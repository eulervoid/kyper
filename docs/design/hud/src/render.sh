#!/bin/sh
# Renders every variant's mockups to docs/design/hud/*.png with headless Chromium.
# CHROME defaults to Playwright's headless shell; any Chrome or Chromium works.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
chrome=${CHROME:-$(ls -d "$HOME"/Library/Caches/ms-playwright/chromium_headless_shell-*/chrome-headless-shell-*/chrome-headless-shell 2>/dev/null | tail -1)}
variants=${*:-a-strip b-corners c-ship d-rail}
for variant in $variants; do
  [ -f "$here/$variant.html" ] || continue
  for scene in main split sheet; do
    "$chrome" --hide-scrollbars --allow-file-access-from-files --window-size=1280,720 \
      --screenshot="$here/../$variant-$scene.png" \
      "file://$here/$variant.html?scene=$scene" >/dev/null 2>&1
  done
  "$chrome" --hide-scrollbars --allow-file-access-from-files --window-size=1280,720 --force-device-scale-factor=2 \
    --screenshot="$here/../$variant-main@2x.png" "file://$here/$variant.html?scene=main" >/dev/null 2>&1
  # 256 colours keep the PNGs small enough for the repository.
  for png in "$here/../$variant"-*.png; do
    magick "$png" -dither FloydSteinberg -colors 256 "PNG8:$png"
  done
done
