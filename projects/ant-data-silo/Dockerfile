# ant-base-db is pgautoupgrade with the database's hand, the Postgres every database runs, with the
# track_commit_timestamp the changelog's commit times need. A local image, never pulled: `make
# release` builds it, see projects/ant-base-db.
FROM ant-base-db:18.7

# The silo's own database: the query role, and the monitoring user. Each source's database is made
# by ant-zookeeper's analytics_sync_schema step.
COPY migrations/ /docker-entrypoint-initdb.d/
