# ant-base-db is pgautoupgrade with the database's hand. The tag is the Postgres version, which
# the hand's pg_dump always matches: ant-data-farm-hand runs this same image. A local image, never
# pulled: ant-data-farm's `make release` builds it, see projects/ant-base-db.
#
# No migrations: ant-zookeeper's database_migration step applies them, and `ah dev` in dev, so a
# version that only adds one builds the same image and leaves the database running.
FROM ant-base-db:18.7
