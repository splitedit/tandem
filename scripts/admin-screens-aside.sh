#!/usr/bin/env bash
# The public app carries no admin screens (Hover's console with model and provider settings), so
# they are moved out of app/ui before a public build. Same list as the Windows workflow.
set -euo pipefail
cd "$(dirname "$0")/../app"
mkdir -p admin-ui
for f in index.html agents.html agents.js app.js app.css studio-input.js input-worklet.js firecrawl.png hills.svg plane.svg sphere.svg notes.svg brand.svg display-italic.woff2 display-normal.woff2 geist.woff2 geist-mono.woff2; do
  if [ -e "ui/$f" ]; then mv "ui/$f" admin-ui/; fi
done
for f in ui/part-*.js ui/instrument-*.svg; do
  if [ -e "$f" ]; then mv "$f" admin-ui/; fi
done
