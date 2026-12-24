# ant-base-db is pgautoupgrade with a database's hand, the Postgres every database runs. A local
# image, never pulled: `make release` builds it, see projects/ant-base-db.
FROM ant-base-db:18.7

COPY migrations/ /docker-entrypoint-initdb.d/
COPY seed-data/ /docker-entrypoint-initdb.d/
