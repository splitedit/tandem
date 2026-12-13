-- Tandem memory: run this once in Supabase (SQL Editor).
create table if not exists public.tandem_runs (
  id         bigint generated always as identity primary key,
  created_at timestamptz not null default now(),
  agent      text,
  window     text,
  goal       text not null,
  ok         boolean not null default false,
  outcome    text,
  steps      jsonb not null default '[]'::jsonb
);

create index if not exists tandem_runs_created_idx on public.tandem_runs (created_at desc);

-- Only the server (service_role key) can read or write. No policies means the public anon key gets nothing.
alter table public.tandem_runs enable row level security;
