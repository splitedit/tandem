-- Accounts for the public Tandem app. Run this once in Supabase (SQL Editor).
-- Plans: 'mortal' (free, 2 hours of Remy working a day), 'god' (no daily limit), 'celestial'.
-- To give someone God mode by hand:
--   update tandem_accounts set plan = 'god' where user_id = (select id from auth.users where email = 'them@example.com');

create table if not exists tandem_accounts (
  user_id uuid primary key references auth.users(id) on delete cascade,
  plan text not null default 'mortal',
  created_at timestamptz not null default now()
);

create table if not exists tandem_usage (
  user_id uuid not null references auth.users(id) on delete cascade,
  day date not null,
  seconds integer not null default 0,
  primary key (user_id, day)
);

-- Website sign-in handed to the desktop app, collected once and only within 10 minutes.
create table if not exists tandem_handoff (
  device text primary key,
  refresh_token text not null,
  user_id uuid not null references auth.users(id) on delete cascade,
  created_at timestamptz not null default now()
);

-- Only the server (service role) reads or writes these.
alter table tandem_accounts enable row level security;
alter table tandem_usage enable row level security;
alter table tandem_handoff enable row level security;

create or replace function tandem_add_usage(p_user uuid, p_day date, p_seconds integer)
returns integer
language sql
security definer
set search_path = public
as $$
  insert into tandem_usage (user_id, day, seconds) values (p_user, p_day, p_seconds)
  on conflict (user_id, day) do update set seconds = tandem_usage.seconds + excluded.seconds
  returning seconds;
$$;

revoke all on function tandem_add_usage(uuid, date, integer) from public, anon, authenticated;
grant execute on function tandem_add_usage(uuid, date, integer) to service_role;
