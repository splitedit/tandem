# The Tandem website

The pages live in `public/` and Vercel serves them from the same project as the API:
`/` (landing), `/download`, `/terms`, `/privacy`, `/signup` and `/plans` (add `?reason=limit` for the
"That's your two hours" version). They were built from the Claude Design canvas; `public/assets/tandem-dc.js`
runs each page's logic (the mascot, the scroll intro, the download window, the sign-in steps and so on).

## Download button: always the newest build

`/api/download` lists this repo's GitHub releases (newest first; every Windows build from the
"Windows app" workflow is one) and sends the visitor the first `*setup.exe` it finds. Nothing to
update when a new build lands. The download page shows the real size and live progress.

Set on Vercel (the repo is private, so the server needs read access):

| Variable | What |
| --- | --- |
| `GITHUB_RELEASES_TOKEN` | A fine-grained GitHub token with **Contents: read-only** on `splitedit/tandem`. |
| `GITHUB_RELEASES_REPO` | Optional. Defaults to `splitedit/tandem`. |
| `DOWNLOAD_URL` | Optional. A fixed link that overrides the releases lookup. |

## Filling the [PLACEHOLDERS]

Every `[SOMETHING LIKE THIS]` on the pages is filled from a Vercel variable named `SITE_` plus the
words in capitals with underscores. Unset ones stay as brackets.

| Shows as | Vercel variable |
| --- | --- |
| `[CONTACT EMAIL]` | `SITE_CONTACT_EMAIL` |
| `[PRIVACY EMAIL]` | `SITE_PRIVACY_EMAIL` |
| `[COMPANY NAME]` | `SITE_COMPANY_NAME` |
| `[REGISTERED ADDRESS]` | `SITE_REGISTERED_ADDRESS` |
| `[PAYMENT PROVIDER]` | `SITE_PAYMENT_PROVIDER` |
| `[GOD CHECKOUT LINK]` | `SITE_GOD_CHECKOUT_LINK` |
| `[APP OPEN LINK]` | `SITE_APP_OPEN_LINK` (the link that opens the app after sign-in) |
| `[CHANGELOG LINK]`, `[X LINK]`, `[YOUTUBE LINK]` | `SITE_CHANGELOG_LINK`, `SITE_X_LINK`, `SITE_YOUTUBE_LINK` |
| `[DATE]`, `[JURISDICTION]`, `[STOP KEY]`, `[MINIMUM RAM]` | `SITE_DATE`, `SITE_JURISDICTION`, `SITE_STOP_KEY`, `SITE_MINIMUM_RAM` |

`[FILE SIZE]` fills itself from the newest release.

Set a variable to `-` to hide its placeholder instead of filling it. Use this for notes to yourself
such as `[REMOVE ONCE THE INSTALLER IS SIGNED]` or `[CONFIRM]`. `site.env` next to this file has
values ready to import into Vercel.

## Sign-up and the Mac waitlist

- `/signup` uses Supabase Auth (email code, and Google if you switch the Google provider on in
  Supabase). It needs `SUPABASE_ANON_KEY` on Vercel next to the existing `SUPABASE_URL`, and the
  site's address added under Supabase → Authentication → URL configuration.
- The Mac waitlist saves to the `waitlist` table: run `supabase-waitlist.sql` once in Supabase (SQL Editor).
