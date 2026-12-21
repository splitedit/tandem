# Tandem's interface (from Hover)

The console, the floating command bar and the review card are Hover's interface:
https://github.com/promptadvisers/hover, version 0.8.10 (commit 53ead6797a), MIT licence
(see LICENSE in this folder, Copyright (c) 2026 Prompt Advisers).

Tandem's changes to Hover's page code:

- Product name shown as Tandem; the logo (scripts/brand.svg) is Tandem's icon.
- Execution model list: DeepSeek through the Tandem server. Hover's other providers are kept in
  `hoverProviders` (layout.js) for later builds.
- Voice list: "Tandem listening" (Tandem's own microphone) and "Text only". Hover's Fish Audio and
  Gemini Live voices and Studio are left out. The mic button turns Tandem's listening on and off
  (`ears_toggle`).
- Console navigation: Session, Research, Memory and Connections.

The pages talk to Tandem through one command, `control` (app/src-tauri/src/hover.rs), using Hover's
operation names, and Tandem sends Hover's "desk" events back. Tandem's cursor overlay is unchanged.

Rebuild after changing anything in public/:

    npm ci --ignore-scripts
    node scripts/build.mjs
    copy dist\* ..\ui\
