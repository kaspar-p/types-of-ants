BEGIN;

-- A column whose comment starts with 'sensitive' is never streamed to ant-data-silo, where anyone
-- with `ah tool query` reads it. These authenticate a client or unlock an object's contents.
comment on column archive_client.token_hash is 'sensitive: credential material for the client it hashes';
comment on column archive_object.encrypted_dek is 'sensitive: a key that, with its KEK, decrypts the object';
comment on column archive_object.tek_derivation_key is 'sensitive: derives the keys that decrypt the object';

insert into migration (migration_label) values ('mark-secrets-sensitive');

COMMIT;
