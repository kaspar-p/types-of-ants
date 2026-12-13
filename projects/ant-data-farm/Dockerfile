# ant-base-db is pgautoupgrade with the database's hand. The tag is the Postgres version, which
# the hand's pg_dump always matches: ant-data-farm-hand runs this same image. A local image, never
# pulled: ant-data-farm's `make release` builds it, see projects/ant-base-db.
FROM ant-base-db:18.7

# Copy all migration/schema files into the database
COPY migrations/ /docker-entrypoint-initdb.d/
