# Tandem for Android

Tandem on an Android phone. Tap the Tandem dot on the screen (or the quick settings button, or the side button), say
what you want, and Remy reads the screen and does the tapping. It uses the same Tandem account and the same server as
the desktop app: the phone holds no AI key, and the server chooses each step.

This app started from [SkySurf](https://github.com/ivtrade777/skysurf) by Forked Lab (MIT licence, see
[LICENSE](LICENSE)). Its screen reading, gestures, overlay, voice and on-phone commands are kept; the direct calls to
the Anthropic API with your own key were replaced with Tandem's server and Tandem's sign-in.

## Read this first

- Tandem gets full control of the screen through Android's accessibility settings. It can open any app and press any
  button, and it can make mistakes. Before it presses a button labelled send, pay, buy, delete, call, share, install or
  similar, the phone asks and waits for a yes. It never types into a password field.
- The check on risky buttons goes by the button's English label. An icon-only button or another language gets no
  question.
- English speech only, through Android's own speech recognizer.
- It has not yet been tested on many phones. Some short commands expect Samsung's apps and labels.

## Install

1. Download the APK from the Tandem website's download page and open it. Android asks you to allow installing apps
   from your browser (or file manager) once: allow it, then install.
2. Open Tandem and go through the setup list:
   1. Sign in with the email of your Tandem account (a 6-digit code is emailed to you).
   2. Allow the microphone.
   3. Turn on screen control: Settings, Accessibility, Installed apps (or Downloaded apps), Tandem, On.
      On Android 13 and later, a sideloaded app may first need "Allow restricted settings": Settings, Apps, Tandem,
      the three-dot menu, Allow restricted settings. Then turn screen control on.
   4. Optional: notification access, so Tandem can read and answer messages.
3. Tap the Tandem dot that now sits on top of the screen, and talk. Say "stop" or touch the screen to stop it.

No separate "draw over other apps" permission is needed: the dot and the pointer are drawn by the accessibility service.

## What leaves the phone

While a command is running, the phone sends these to Tandem's server, signed in with your account:

- the words you said,
- the list of things on the screen: labels and text of the app in front, so also any messages, names or numbers that
  are visible (password fields are left out),
- a screenshot, when the screen has too few labels to work from (games, photos, maps),
- notes saved earlier on the phone that fit the request.

The server passes them to its AI to choose the next actions and counts the cost against your Tandem plan, like the
desktop app. Speech is turned into text by Android's own recognizer.

## How it works

| File | Job |
|---|---|
| `Voice.kt`, `Mic.kt` | Microphone, speech recognizer, talking back |
| `core/Ears.kt` | Decides when a sentence is finished |
| `core/Commands.kt` | The short commands the phone does by itself (volume, light, timer, open an app...) |
| `Eyes.kt`, `core/Screen.kt` | Reads the screen as a numbered list of buttons and fields |
| `Brain.kt` | The streaming call to Tandem's server (`/api/phone`) |
| `Account.kt` | Tandem sign-in: email code, session, the server's current address |
| `core/Protocol.kt` | One line from the AI is one action |
| `Agent.kt` | The loop: screen to the server, actions back, repeat until done |
| `Hands.kt` | Taps, swipes and typing through the accessibility service |
| `core/Risk.kt` | The check before risky buttons |
| `Overlay.kt` | The dot, bar and pointer drawn over other apps |

The instructions the AI works from are on the server, in `api/api/_phone.js`.

## Build

JDK 17 and the Android SDK (API 35):

```
cd android
./gradlew assembleRelease     # app/build/outputs/apk/release/
./gradlew testDebugUnitTest   # the core/ tests, no phone needed
```

`TANDEM_API_BASE` sets the server address built into the app (default `https://trytandem.vercel.app`).
GitHub Actions (`.github/workflows/android.yml`) builds and signs the APK on every push to main and publishes it in a
release named `android-build-N`, which the download page serves. The signing key comes from the repository secrets
`ANDROID_KEYSTORE_B64`, `ANDROID_KEYSTORE_PASSWORD` and `ANDROID_KEY_ALIAS` when they are set; otherwise CI makes a
key once and keeps it in the Actions cache. Keep the same key, or installed copies can't update.
