-- Accounts for the public Tandem app. Run this once in Supabase (SQL Editor).
-- Plans: 'mortal' (free, a daily budget of cost: TANDEM_FREE_BUDGET_USD), 'god' (no daily limit), 'celestial'.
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

-- Usage by cost (December 2026): each day keeps what Remy's work was charged (millionths of a dollar,
-- at the markup), how many paid requests there were, when the day's use started and when the limit
-- was hit. tandem_usage_report shows how fast each person reaches their limit.
alter table tandem_usage add column if not exists micro_usd bigint not null default 0;
alter table tandem_usage add column if not exists calls integer not null default 0;
alter table tandem_usage add column if not exists first_at timestamptz;
alter table tandem_usage add column if not exists limit_at timestamptz;

create or replace function tandem_add_cost(p_user uuid, p_day date, p_micro bigint, p_limit bigint)
returns bigint
language sql
security definer
set search_path = public
as $$
  insert into tandem_usage (user_id, day, micro_usd, calls, first_at, limit_at)
  values (p_user, p_day, p_micro, 1, now(), case when p_limit > 0 and p_micro >= p_limit then now() end)
  on conflict (user_id, day) do update set
    micro_usd = tandem_usage.micro_usd + excluded.micro_usd,
    calls = tandem_usage.calls + 1,
    first_at = coalesce(tandem_usage.first_at, now()),
    limit_at = coalesce(tandem_usage.limit_at,
      case when p_limit > 0 and tandem_usage.micro_usd + excluded.micro_usd >= p_limit then now() end)
  returning micro_usd;
$$;

revoke all on function tandem_add_cost(uuid, date, bigint, bigint) from public, anon, authenticated;
grant execute on function tandem_add_cost(uuid, date, bigint, bigint) to service_role;

create or replace view tandem_usage_report as
  select u.day, a.email, coalesce(t.plan, 'mortal') as plan, u.calls,
         round(u.micro_usd / 1e6, 4) as charged_usd, round(u.micro_usd / 5e6, 4) as cost_usd_at_5x,
         u.first_at, u.limit_at, u.limit_at - u.first_at as time_to_limit
  from tandem_usage u
  join auth.users a on a.id = u.user_id
  left join tandem_accounts t on t.user_id = u.user_id;

revoke all on tandem_usage_report from public, anon, authenticated;
grant select on tandem_usage_report to service_role;

-- Setup finished, kept on the account so a reinstall or another PC skips the app's setup screens.
alter table tandem_accounts add column if not exists setup_done boolean not null default false;
alter table tandem_accounts add column if not exists setup_at timestamptz;
