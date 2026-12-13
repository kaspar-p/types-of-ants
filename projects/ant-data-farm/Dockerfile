FROM pgautoupgrade/pgautoupgrade:18-trixie

# Copy all migration/schema files into the database
COPY migrations/ /docker-entrypoint-initdb.d/
