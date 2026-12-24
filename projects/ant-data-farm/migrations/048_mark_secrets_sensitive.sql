BEGIN;

-- A column whose comment starts with 'sensitive' is never streamed to ant-data-silo, where anyone
-- with `ah tool query` reads it. These are what logs a user in, or would once guessed offline.
comment on column registered_user.password_hash is 'sensitive: logs the user in, and an offline guess at it is a guess at their password';
comment on column verification_attempt.one_time_code is 'sensitive: logs the user in while it is unexpired';
comment on column api_token.api_token_hash is 'sensitive: credential material for the token it hashes';

insert into migration (migration_label)
values
  ('mark-secrets-sensitive')
;

COMMIT;
