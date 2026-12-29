# Moving a project

This is the notes / instructions taken during 2026-09-20 movement of
`ant-backing-it-up` from `antworker001` (where all the webserver stuff is) to
`antworker003`, where not much runs.

For stateless services, it's like:

1. Add new service, deploy it.
2. Migrate data if there is any.
3. Deactivate old service.

For batch services that can miss a run, it's like:

1. Add new service.
2. Migrate data if there is any to new host.
3. Deactivate old service.
4. Deploy new service.

## Step 1: Add the new `services.json` entry

The deployment system needs to understand where to deploy the new project.

## Step 2: Remove the old `services.json` entry

But remember which host it was on, to recover its persistence directory at some
point.

## Step 3: Redeploy

Run `ah deploy <project>` to get it deployed. This will then have TWO concurrent
instances running, ensure that's fine...

## Step 4: Migrate the data

Recall the host from Step 2. SSH into it and grab the data.

Move the data from the persistence directory from one host to another. No easy
tool exists for this atm.

## Step 5: Deactivate the service on the previous host

Check the new instance passes in Consul, next to the old one:

```bash
$ ah tool cluster services SERVICE
```

Then recall the host from Step 2. Its `ant-host-agent` has an API for
deactivating the service, which stops it and takes it out of Consul. `ah curl`
calls it from the laptop, with `ah dev ant-matchmaker client` running:

```bash
$ ah curl ant-host-agent:infra/service/service --host HOST -X DELETE -H 'Content-Type: application/json' -d '{"service_id":"SERVICE"}'
Service disabled.
```

`ah tool cluster services SERVICE` then lists only the new host.
