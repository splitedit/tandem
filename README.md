# Tandem (working name)

Hold the **Windows key**, say what you want, let go. A pill at the top of the screen shows it's
listening, then switches to **agents mode**: one agent per app, each with its own coloured cursor
and a "Tandem is working in …" frame around the window it controls. A small buddy cursor sits by
your mouse the whole time.

Private. The product name is still to be decided; "Tandem" is a placeholder everywhere.

## How it works

1. **Hold the Windows key alone** (350 ms). A quick tap still opens Start, and Windows shortcuts
   (Win+E, Win+D…) still work. While listening, the pill shows live mic bars.
2. **Talk naturally.** Your voice streams live to Deepgram (`/api/voice-token` hands the app a
   60-second key). Each command is acted on the moment it's complete, while you keep talking:
   in "open Notepad and type hello", Notepad opens as soon as "open Notepad and" is heard, and
   "type hello" follows the moment it's final. Commands from one sentence run in order. An installed
   app is opened on the PC itself with no planning at all. If live streaming can't start, Tandem falls
   back to sending each phrase when you pause (`/api/transcribe`).
3. **Questions and "find me…" requests** go to web research (`/api/plan` → `_research.js`): it
   searches, reads the top pages and answers only from what they say, then opens the best page
   (for a download, the official download page). Set `TAVILY_API_KEY` or `BRAVE_API_KEY` for the
   best results; without either it uses DuckDuckGo's plain results.
   The audio goes to `/api/transcribe` (Deepgram) when streaming is off. Tandem reads what's on screen: the
   window you were in, all open window titles, that window's controls through Windows UI
   Automation (cheap text, exact positions) and one shrunk screenshot.
3. **`/api/plan`** (Claude) either answers in the pill or splits the job into agents, one per window.
4. **Each agent** runs on its own thread: read its window's controls → `/api/step` (fast, cheap
   model) returns one action → the cursor flies to the control → the action happens through UI
   Automation (press, set text, focus) without touching your mouse → repeat. Screenshots only when
   an agent asks to look.
5. **Honest results:** an agent may only say done when the screen shows it, and the message you
   see is what it actually achieved. If it starts repeating itself it stops and says so.
6. **Safety:** Esc or the pill's Stop ends every agent. Anything that sends, posts, pays, deletes,
   installs or closes unsaved work waits for your Yes in the pill. Agents never type passwords.
   Agents can use the real mouse (click, double click, right click, scroll); set `"mouse_off": true` in the config to turn that off.

## Layout

```
app/src-tauri/   Rust + Tauri 2 desktop app
  src/hotkey.rs    Windows-key hold detection (low-level keyboard hook), Esc
  src/voice.rs     microphone -> 16 kHz WAV, mic level for the pill
  src/screen.rs    shrunk JPEG screenshot
  src/uia.rs       read a window's controls; press / set text / focus through UI Automation
  src/input.rs     window list, typing, shortcuts, optional mouse fallback
  src/agents.rs    the agent loop, one thread per agent
  src/flow.rs      press -> listen -> plan -> agents -> done
  src/ui.rs        overlay + pill windows, tray, events
app/ui/          overlay.html/js (cursors, frames), setup.html/js (first-run setup),
                 notch.html/js/css + remy-anim.css (the notch at the top of the screen and the app that opens from it)
api/             Vercel functions: transcribe, plan, step (keys stay here)
```

## Run it

Server (Vercel): set `TANDEM_KEY`, `ANTHROPIC_API_KEY`, `DEEPGRAM_API_KEY` (optional
`PLAN_MODEL`, `STEP_MODEL`) and deploy the repo.

App: nothing to set up. There are two builds from the same code:

- the public app (released on every push to main): each person signs in with their own account
  from the website; it carries no key, no model or plan settings and no admin screens
- the admin app (`--features admin`): model and plan choices, API keys and the admin key; never
  released, only kept as a private download on each Actions run

GitHub settings (Settings → Secrets and variables → Actions):

- secret `TANDEM_KEY`: the same value as `TANDEM_KEY` on Vercel, built into the admin app only
  (without it the admin app is skipped)
- variable `TANDEM_API_BASE` (optional): the website's address, default `https://trytandem.vercel.app`

Accounts need `SUPABASE_URL`, `SUPABASE_ANON_KEY`, `SUPABASE_SERVICE_KEY` on Vercel and
`api/supabase-accounts.sql` run once in Supabase. The free plan allows 2 hours of Remy working a day
(`TANDEM_FREE_SECONDS` to change it). When the website moves to a new domain, installed apps
follow it by themselves (`/api/where`).

Build on Windows, macOS or Linux: `cd app && npx @tauri-apps/cli@2 dev` (or `build`), with `TANDEM_API` set for a
local server; add `--features admin` and `TANDEM_KEY` for the admin app.
Every push to `main` builds both on GitHub Actions; only the public installer is published.

## Mac and Linux

The same app runs on macOS and Linux, each through its own system:

- **macOS** (`*_mac.rs`, `mac_sys.rs`): hold **Command** alone to talk (Input Monitoring), controls
  are read and pressed through the Accessibility API (AXUIElement), windows come from Quartz Window
  Services, input is Quartz events (CGEvent), screenshots need Screen Recording. Settings live in
  `~/Library/Application Support/Tandem`, secrets in the login Keychain.
- **Linux** (`*_linux.rs`, `linux_sys.rs`): hold **Super** alone to talk (read from `/dev/input` for
  people in the `input` group, otherwise from X11), controls are read through AT-SPI (the
  accessibility bus), windows through EWMH on X11, input through XTest, or `ydotool` on Wayland
  when it's installed. Settings live in `~/.config/Tandem`, secrets in the Secret Service
  (GNOME Keyring, KWallet). On Wayland, other apps' windows can't be listed or moved, so an X11
  session works best.

`.github/workflows/mac-linux.yml` builds a `.dmg` for Apple silicon and one for Intel Macs, an
AppImage and a `.deb` on every push to `main` and publishes them as a GitHub Release
(`mac-linux-build-N`); the download page offers each (`/api/download?os=mac-arm|mac-intel|linux|linux-deb`).
The Mac app is signed ad hoc only: without an Apple Developer ID (secrets `APPLE_CERTIFICATE`,
`APPLE_CERTIFICATE_PASSWORD`, `APPLE_SIGNING_IDENTITY`, `APPLE_ID`, `APPLE_PASSWORD`, `APPLE_TEAM_ID`)
it can't be notarized, so the first open needs right-click > Open.

## Android

`android/` is Tandem for Android phones (Android 11 or later), based on SkySurf by Forked Lab (MIT, see
`android/LICENSE`). It reads and works other apps through Android's accessibility service, draws its dot and pointer as
an accessibility overlay, and hears through Android's own speech recognizer. It signs in with the same accounts
(`/api/otp`, `/api/session`) and thinks on the server: `/api/phone` (`api/api/_phone.js`, routed through `tools.js`)
holds the phone's instructions and streams the AI's action lines back as they are written. Optional `PHONE_MODEL` on
Vercel picks its model (default: the step model). `.github/workflows/android.yml` builds and signs the APK on every
push to main and publishes it as `android-build-N`; the download page offers it (`/api/download?os=android`). Set the
secrets `ANDROID_KEYSTORE_B64`, `ANDROID_KEYSTORE_PASSWORD` and `ANDROID_KEY_ALIAS` to sign with your own key;
without them CI makes one key on main and keeps it in the Actions cache. See `android/README.md`.

## Next

- Show me mode: web research for tutorials + pointing (no clicking), the cheap mode.
- Accounts and credits (reuse Split's), live transcript while you talk, "Hey Tandem" wake word.
