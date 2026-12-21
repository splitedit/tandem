-- Website waitlists (the Mac waitlist on /download). Run this once in Supabase (SQL Editor).
create table if not exists waitlist (
  id bigint generated always as identity primary key,
  email text not null,
  list text not null default 'mac',
  created_at timestamptz not null default now(),
  unique (email, list)
);
alter table waitlist enable row level security;
grant select, insert, update, delete on waitlist to service_role;
