-- Tandem memory and learning. Run this in Supabase (SQL Editor). It is safe to run more than once:
-- it creates what is missing and leaves existing rows alone. Only the server (service_role key) can read
-- or write these tables: RLS is on with no policies, so the public anon key gets nothing.

-- 1. Runs: one row per finished agent run (raw history). Existing table, with new columns.
create table if not exists public.tandem_runs (
  id         bigint generated always as identity primary key,
  created_at timestamptz not null default now(),
  agent      text,
  "window"   text,
  goal       text not null,
  ok         boolean not null default false,
  outcome    text,
  steps      jsonb not null default '[]'::jsonb
);

alter table public.tandem_runs
  add column if not exists job_uid      text,                 -- one spoken request (all its agents)
  add column if not exists run_uid      text,                 -- this agent's run
  add column if not exists status       text,                 -- done | failed | stopped (Esc)
  add column if not exists failed_step  integer,              -- the step it was on when it failed or was stopped
  add column if not exists rating       text,                 -- good | corrected | null (not rated)
  add column if not exists rated_at     timestamptz,
  add column if not exists mode         text,                 -- quick | standard | deep for research agents
  add column if not exists app          text,
  add column if not exists playbook_ids bigint[] not null default '{}',
  add column if not exists install_id   text;

create index if not exists tandem_runs_created_idx on public.tandem_runs (created_at desc);
create index if not exists tandem_runs_job_idx on public.tandem_runs (job_uid);
create index if not exists tandem_runs_run_uid_idx on public.tandem_runs (run_uid);

-- 2. Steps: one row per action an agent took.
create table if not exists public.tandem_steps (
  id           bigint generated always as identity primary key,
  created_at   timestamptz not null default now(),
  job_uid      text,
  run_uid      text not null,
  agent        text,
  step_no      integer not null,
  window_title text,                                        -- what it saw: the window or page title
  url          text,                                        -- the address bar, in a browser
  screen_fp    text,                                        -- fingerprint of the screen (controls + title)
  action       jsonb not null default '{}'::jsonb,          -- kind, control, keys, text, label
  result       text,                                        -- what happened
  note         text,                                        -- the agent's own running note
  install_id   text
);
create index if not exists tandem_steps_run_idx on public.tandem_steps (run_uid, step_no);
create index if not exists tandem_steps_created_idx on public.tandem_steps (created_at desc);

-- 3. Tasks: the agents of a job (position 0 of each run) and each agent's own checklist (1, 2, ...).
create table if not exists public.tandem_tasks (
  id          bigint generated always as identity primary key,
  created_at  timestamptz not null default now(),
  updated_at  timestamptz not null default now(),
  job_uid     text,
  run_uid     text not null,
  position    integer not null default 0,
  kind        text not null default 'subtask' check (kind in ('agent', 'subtask')),
  title       text not null,
  status      text not null default 'pending' check (status in ('pending', 'active', 'done', 'failed', 'skipped')),
  depends_on  text,
  result      text,
  install_id  text,
  unique (run_uid, position)
);
create index if not exists tandem_tasks_job_idx on public.tandem_tasks (job_uid);

-- 4. Research notes: one row per source read, kept apart from the agent's trimmed history,
--    so a stopped research can resume and the summary is written from real sources.
create table if not exists public.tandem_notes (
  id          bigint generated always as identity primary key,
  created_at  timestamptz not null default now(),
  job_uid     text,
  run_uid     text not null,
  agent       text,
  topic       text,
  topic_key   text not null,
  url         text,
  title       text,
  notes       jsonb not null default '[]'::jsonb,
  new_info    text,                                         -- high | low | none
  install_id  text
);
create index if not exists tandem_notes_topic_idx on public.tandem_notes (topic_key, created_at desc);
create index if not exists tandem_notes_run_idx on public.tandem_notes (run_uid);

-- 5. Apps: one row per app Tandem has worked in.
create table if not exists public.tandem_apps (
  id            bigint generated always as identity primary key,
  created_at    timestamptz not null default now(),
  name          text not null,
  window_match  text,
  kind          text not null default 'native' check (kind in ('browser', 'native', 'web')),
  use_count     integer not null default 0,
  last_used_at  timestamptz not null default now(),
  install_id    text
);
create unique index if not exists tandem_apps_key_idx on public.tandem_apps (name, kind, (coalesce(install_id, '')));

-- 6. Playbooks: how a kind of job is done in an app, learned from runs and from how-to lookups.
create table if not exists public.tandem_playbooks (
  id               bigint generated always as identity primary key,
  created_at       timestamptz not null default now(),
  updated_at       timestamptz not null default now(),
  app              text not null,
  task_type        text not null,
  title            text,
  keywords         text[] not null default '{}',
  steps            jsonb not null default '[]'::jsonb,
  tips             jsonb not null default '[]'::jsonb,
  pitfalls         jsonb not null default '[]'::jsonb,
  source           text not null default 'run' check (source in ('run', 'lookup', 'manual')),
  success_count    integer not null default 0,
  fail_count       integer not null default 0,
  confidence       real not null default 0.5,
  last_used_at     timestamptz,
  last_success_at  timestamptz,
  install_id       text
);
create unique index if not exists tandem_playbooks_key_idx on public.tandem_playbooks (app, task_type, (coalesce(install_id, '')));
create index if not exists tandem_playbooks_keywords_idx on public.tandem_playbooks using gin (keywords);
create index if not exists tandem_playbooks_app_idx on public.tandem_playbooks (app, confidence desc);

-- 7. Corrections: what the person said went wrong, and their fix.
create table if not exists public.tandem_corrections (
  id               bigint generated always as identity primary key,
  created_at       timestamptz not null default now(),
  updated_at       timestamptz not null default now(),
  job_uid          text,
  run_uid          text,
  app              text,
  task_type        text,
  step_no          integer,
  goal             text,
  what_went_wrong  text not null,
  fix              text,                                    -- null until the person explains (Esc with no reason)
  status           text not null default 'open' check (status in ('open', 'fixed', 'verified')),
  fixed_in_version text,
  playbook_id      bigint references public.tandem_playbooks (id) on delete set null,
  install_id       text
);
create index if not exists tandem_corrections_job_idx on public.tandem_corrections (job_uid);
create index if not exists tandem_corrections_status_idx on public.tandem_corrections (status, created_at desc);

-- Counts an app as used (one row per app, use_count goes up).
create or replace function public.tandem_touch_app(p_name text, p_window text, p_kind text, p_install text)
returns void
language sql
security definer
set search_path = public
as $$
  insert into public.tandem_apps (name, window_match, kind, use_count, last_used_at, install_id)
  values (lower(p_name), p_window, coalesce(p_kind, 'native'), 1, now(), p_install)
  on conflict (name, kind, (coalesce(install_id, ''))) do update
    set use_count    = public.tandem_apps.use_count + 1,
        last_used_at = now(),
        window_match = coalesce(excluded.window_match, public.tandem_apps.window_match);
$$;

-- Rates playbooks after a run. Success is only recorded when the person said "good".
-- confidence = (successes + 1) / (successes + failures + 2), so a new playbook starts at 0.5,
-- only a success raises it, and every failure lowers it.
create or replace function public.tandem_rate_playbooks(p_ids bigint[], p_success boolean)
returns void
language sql
security definer
set search_path = public
as $$
  update public.tandem_playbooks
     set success_count   = success_count + case when p_success then 1 else 0 end,
         fail_count      = fail_count + case when p_success then 0 else 1 end,
         confidence      = (success_count + case when p_success then 1 else 0 end + 1)::real
                           / (success_count + fail_count + 3)::real,
         last_success_at = case when p_success then now() else last_success_at end,
         last_used_at    = now(),
         updated_at      = now()
   where id = any (p_ids);
$$;

-- Only the server may call these.
revoke all on function public.tandem_touch_app(text, text, text, text) from public, anon, authenticated;
revoke all on function public.tandem_rate_playbooks(bigint[], boolean) from public, anon, authenticated;
grant execute on function public.tandem_touch_app(text, text, text, text) to service_role;
grant execute on function public.tandem_rate_playbooks(bigint[], boolean) to service_role;

-- The server's service_role key needs these to read and write the tables (a new project does not always
-- grant them, and without them every save fails with "permission denied").
grant usage on schema public to service_role;
grant select, insert, update, delete on
  public.tandem_runs, public.tandem_steps, public.tandem_tasks, public.tandem_notes,
  public.tandem_apps, public.tandem_playbooks, public.tandem_corrections
  to service_role;
grant usage, select on all sequences in schema public to service_role;

alter table public.tandem_runs        enable row level security;
alter table public.tandem_steps       enable row level security;
alter table public.tandem_tasks       enable row level security;
alter table public.tandem_notes       enable row level security;
alter table public.tandem_apps        enable row level security;
alter table public.tandem_playbooks   enable row level security;
alter table public.tandem_corrections enable row level security;

-- Shared cache for web searches and page reads (api/api/_cache.js). Rows expire on their own and a daily
-- job removes the old ones. Same rule as the other tables: RLS on, no policies, only the server key reads it.
create table if not exists public.tandem_cache (
  key text primary key,
  kind text not null,
  value jsonb not null,
  expires_at timestamptz not null,
  created_at timestamptz not null default now()
);
create index if not exists tandem_cache_expires_idx on public.tandem_cache (expires_at);
alter table public.tandem_cache enable row level security;
select cron.schedule('prune-tandem-cache', '29 3 * * *', $$delete from public.tandem_cache where expires_at < now()$$);

-- 9. App knowledge, shared by everyone who uses Tandem (Phase 5): what an app's menus, shortcuts and help
-- pages offer, read once on a first visit by whoever opens the app first, then reused by every PC. One row per
-- app, app version (major number) and Windows language. Same rule as the other tables: only the server key.
create table if not exists public.tandem_app_knowledge (
  id          bigint generated always as identity primary key,
  app         text not null,
  version     text not null default '',
  lang        text not null default '',
  items       jsonb not null default '[]'::jsonb,
  help        jsonb not null default '[]'::jsonb,
  shortcuts   jsonb not null default '[]'::jsonb,
  learned_by  text,
  uses        integer not null default 0,
  created_at  timestamptz not null default now(),
  updated_at  timestamptz not null default now()
);
create unique index if not exists tandem_app_knowledge_key_idx on public.tandem_app_knowledge (app, version, lang);
alter table public.tandem_app_knowledge enable row level security;
grant select, insert, update, delete on public.tandem_app_knowledge to service_role;
grant usage, select on all sequences in schema public to service_role;
create or replace function public.tandem_used_app_knowledge(p_id bigint) returns void
language sql security definer set search_path = public as $$
  update public.tandem_app_knowledge set uses = uses + 1 where id = p_id;
$$;
revoke all on function public.tandem_used_app_knowledge(bigint) from public, anon, authenticated;
grant execute on function public.tandem_used_app_knowledge(bigint) to service_role;

-- Saved workflows (from Hover), shared by every PC: named workflows and how often a job worked.
create table if not exists tandem_workflows (
  name text primary key,
  title text not null,
  request text not null default '',
  app text not null default '',
  steps jsonb not null default '[]'::jsonb,
  runs integer not null default 0,
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now()
);
create table if not exists tandem_workflow_repeats (
  signature text primary key,
  runs integer not null default 0,
  last_request text not null default '',
  app text not null default '',
  steps jsonb not null default '[]'::jsonb,
  offered boolean not null default false,
  updated_at timestamptz not null default now()
);
alter table tandem_workflows enable row level security;
alter table tandem_workflow_repeats enable row level security;
grant select, insert, update, delete on tandem_workflows to service_role;
grant select, insert, update, delete on tandem_workflow_repeats to service_role;
