BEGIN;

create schema typesofants;
set search_path to typesofants;
alter database typesofants set search_path to typesofants;

create or replace function random_string(int) returns varchar(64) as $$
  select substr(md5(random()::varchar(64)), 0, $1+1);
$$ language sql;

create table migration (
  migration_id text primary key default ('m-' || random_string(8)), -- Unique migration ID
  migration_seq serial not null, -- The sequence number, in order.
  migration_label varchar(255) unique not null, -- Human readable label
  created_at timestamp with time zone not null default now(),
  updated_at timestamp with time zone not null default now()
);

create table project (
  project_id text primary key not null, -- Identifiable label, e.g. 'ant-data-farm'

  owned boolean not null, -- Whether we own this project. True for 'ant-data-farm', false for some WebDAV deployments owning backups

  created_at timestamp with time zone not null default now(),
  updated_at timestamp with time zone not null default now(),
  deleted_at timestamp with time zone
);

create table architecture (
  architecture_id text primary key,

  rust_target varchar(255), -- The target name for the Rust cross compiler to consume.
  docker_platform varchar(255), -- The docker platform for publishing images meant for this host.
  prometheus_os varchar(255), -- The OS component in Prometheus installs
  prometheus_arch varchar(255) -- The Arch component in Prometheus installs
);

create table host (
  host_id text primary key,
  
  architecture_id text not null, -- The architecture of the host

  constraint fk_architecture foreign key (architecture_id) references architecture(architecture_id)
);

-- A generic revision/version of a project. May have multiple artifacts,
-- one per architecture of the destination hosts.
create table revision (
  revision_id text primary key default ('rev-' || random_string(10)),

  project_id text not null, -- The project building into this revision.
  
  activated_at timestamp with time zone, -- Present if the revision is ACTIVATED (all required artifacts registered)

  revision_seq serial not null, -- The sequence number, in order. Logical clock to order revisions.

  created_at timestamp with time zone not null default now(),
  updated_at timestamp with time zone not null default now(),
  deleted_at timestamp with time zone,

  foreign key (project_id) references project(project_id)
);

-- A build artifact produced by a project. Architecture-specific but environment-agnostic, should be
-- deployable to beta/prod/other envs.
create table artifact (
  artifact_id text primary key default ('a-' || random_string(10)),

  revision_id text not null, -- The revision of this project.
  project_id text not null, -- The project that was built into this revision.
  -- The version associated with this build of the project.
  -- This is different from revision_id, because revision_id is a single identifier ACROSS build client
  -- invocations, whereas build_version is unique to each build client run. This is done so that
  -- the client can't have 
  architecture_id text, -- The architecture this project was built for. If NULL, is platform-agnostic.
  -- Cannot have multiple of the same project and version within a revision
  unique (revision_id, project_id, architecture_id),
  
  build_version text not null,

  local_path text not null, -- The local filesystem path to the artifact, where it was saved.
  size_bytes bigint not null, -- Size of the artifact in bytes.
  fingerprint text not null, -- SHA256 hash of the artifact content.

  created_at timestamp with time zone not null default now(),
  updated_at timestamp with time zone not null default now(),
  deleted_at timestamp with time zone,

  foreign key (revision_id) references revision(revision_id),
  foreign key (architecture_id) references architecture(architecture_id)
);

create table project_instance (
  project_instance_id text primary key default ('proj-i-' || random_string(10)),

  artifact_id text not null, -- The artifact that's deployed.
  host_id text not null, -- The host it's deployed onto.

  environment varchar(16), -- "prod", "beta", "dev". Null means the project is environment-agnostic.

  created_at timestamp with time zone not null default now(),
  updated_at timestamp with time zone not null default now(),
  deleted_at timestamp with time zone,

  foreign key (artifact_id) references artifact(artifact_id),
  foreign key (host_id) references host(host_id)
);

create table deployment_pipeline (
  deployment_pipeline_id text primary key default ('pipe-' || random_string(10)),

  deployment_pipeline_name text unique not null, -- Human readable name, also unique.

  created_at timestamp with time zone not null default now(),
  updated_at timestamp with time zone not null default now(),
  deleted_at timestamp with time zone
);

create table host_group (
  host_group_id text primary key default ('hostgroup-' || random_string(10)),

  host_group_name text unique not null, -- Human readable name.
  host_group_description text,

  project_id text not null, -- The project that this group of hosts deploys. Each host gets its own copy.

  -- The environment deployed onto these hosts. One of "dev", "beta", or "prod".
  -- This selects the environment variables this host is given.
  environment text not null, 

  created_at timestamp with time zone not null default now(),
  updated_at timestamp with time zone not null default now(),
  deleted_at timestamp with time zone,

  foreign key (project_id) references project(project_id)
);

create table host_group_host (
  host_group_id text not null, -- The semantic name of the host group, e.g. "ant-on-the-web/beta"
  host_id text not null, -- The host in the group.

  primary key (host_group_id, host_id),

  created_at timestamp with time zone not null default now(),
  updated_at timestamp with time zone not null default now(),
  deleted_at timestamp with time zone,

  foreign key (host_group_id) references host_group(host_group_id),
  foreign key (host_id) references host(host_id)
);

create table deployment_pipeline_stage (
  deployment_pipeline_stage_id text primary key default ('stage-' || random_string(10)),

  deployment_pipeline_id text not null, -- The pipeline this stage is a part of.
  stage_name text not null, -- The name of the stage, e.g. "beta" or whatever.

  unique (deployment_pipeline_id, stage_name), -- Stages unique in a pipeline.

  stage_type text not null, -- Either 'build' or 'deploy', right now.

  stage_type_build_project_id text, -- If the type is 'build', then the project that this stage is meant to be building.

  created_at timestamp with time zone not null default now(),
  updated_at timestamp with time zone not null default now(),
  deleted_at timestamp with time zone,

  foreign key (deployment_pipeline_id) references deployment_pipeline(deployment_pipeline_id),
  foreign key (stage_type_build_project_id) references project(project_id)
);

-- This encodes a generic graph but we likely won't allow that in the pipeline...
create table deployment_pipeline_stage_edge (
  from_stage_id text not null, -- The LEFT SIDE of the adjacency, of the edge. Happens BEFORE.
  to_stage_id text not null, -- The RIGHT SIDE of the adjacency, of the edge. Happens AFTER.

  primary key (from_stage_id, to_stage_id),

  created_at timestamp with time zone not null default now(),
  updated_at timestamp with time zone not null default now(),
  deleted_at timestamp with time zone,

  foreign key (from_stage_id) references deployment_pipeline_stage(deployment_pipeline_stage_id),
  foreign key (to_stage_id) references deployment_pipeline_stage(deployment_pipeline_stage_id)
);

-- If the stage type is "deploy", then these are the host groups present within that stage.
create table deployment_pipeline_stage_host_group (
  deployment_pipeline_stage_id text not null, -- The pipeline stage the host group is in
  host_group_id text not null, -- The host group in that stage.

  primary key (deployment_pipeline_stage_id, host_group_id),

  created_at timestamp with time zone not null default now(),
  updated_at timestamp with time zone not null default now(),
  deleted_at timestamp with time zone,

  foreign key (deployment_pipeline_stage_id) references deployment_pipeline_stage(deployment_pipeline_stage_id),
  foreign key (host_group_id) references host_group(host_group_id)
);

create table deployment (
  deployment_id text primary key default ('d-' || random_string(16)),

  revision_id text not null, -- The project revision that was deployed to that stage.
  deployment_event text not null, -- JSON-encoded, the event document that signifies what happened.

  unique(revision_id, deployment_event),

  deployment_seq serial not null, -- The sequence number, in order. Logical clock to order events.
  created_at timestamp with time zone not null default now(),

  foreign key (revision_id) references revision(revision_id)
);

create table deployment_job (
  deployment_job_id text primary key default ('job-' || random_string(16)),

  revision_id text not null, -- The project revision that was deployed to that stage.
  deployment_event text not null, -- JSON-encoded, the event document that signifies what happened.

  -- unique(revision_id, target_type, target_id, event_name), Commented because retries

  is_success boolean, -- Once the job was finished, was it successful?
  is_retryable boolean, -- This will be true if the job is marked as retryable, and then future iterations will try again.
  
  -- The states of a job (started_at, finished_at):
  --   started_at=null, finished_at=null: The job is PENDING and ready to be taken.
  --   started_at=..., finished_at=null: The job has been taken and is actively being worked on.
  --   started_at=..., finished_at=...: The job is finished, see is_success for the outcome status
  --   started_at=null, finished_at=...: IMPOSSIBLE
  started_at timestamp with time zone, -- Once the job is STARTED. If this is NULL, the job can be taken and is effectively pending.
  finished_at timestamp with time zone, -- Once the job is finished, the timestamp it finished at.

  created_at timestamp with time zone not null default now(),
  updated_at timestamp with time zone not null default now(),

  foreign key (revision_id) references revision(revision_id)
);

create table secret (
  secret_id text primary key default ('secret-' || random_string(32)),
  
  secret_name text not null, -- Human-knowable name of the secret, e.g. "tls_cert" or "jwt".
  secret_version int not null, -- A sequential version of the secret.
  secret_environment varchar(16), -- "prod", "beta", ...
   
  -- Example: ('jwt', 1, 'prod') is unique but different from ('jwt', 2, 'prod')
  -- and they are both different from any beta secret like ('jwt', 1, 'beta')
  unique (secret_name, secret_version, secret_environment),

  valid_for_seconds int not null, -- How long the secret is still valid, after its created_at date, in seconds
  secret_value bytea not null, -- The value of the secret, in bytes. May need to be stringified to be read.

  created_at timestamp with time zone not null default now(),
  updated_at timestamp with time zone not null default now(),
  deleted_at timestamp with time zone
);

create table project_secret (
  project_instance_id text not null, -- The project instance using this secret.
  secret_id text not null, -- The exact secret being used.

  primary key (project_instance_id, secret_id),

  created_at timestamp with time zone not null default now(),
  updated_at timestamp with time zone not null default now(),
  deleted_at timestamp with time zone,

  constraint fk_project foreign key (project_instance_id) references project_instance(project_instance_id),
  constraint fk_secret foreign key (secret_id) references secret(secret_id)
);

-- =============================================================================
-- Pipeline Engine
-- =============================================================================

create table pipeline_engine_pipeline (
  pipeline_id text primary key default ('pipe-' || random_string(12)),

  project_id text not null, -- The project this pipeline deploys.
  revision_id text not null, -- The revision being deployed. revision.revision_seq provides FIFO ordering.

  state text not null default 'active', -- building | active | failed | superseded | finished | cancelled | unwinding | unwound

  created_at timestamp with time zone not null default now(),
  updated_at timestamp with time zone not null default now(),
  finished_at timestamp with time zone,

  unique (revision_id),

  foreign key (project_id) references project(project_id),
  foreign key (revision_id) references revision(revision_id)
);

create table pipeline_engine_node (
  node_id text primary key default ('node-' || random_string(12)),

  pipeline_id text not null, -- The pipeline this node belongs to.

  event text not null, -- JSON blob identifying this node. Opaque to the engine, deserialized by the application.
  resource_key text, -- Opaque string for FIFO scheduling. NULL = no resource contention.
  is_unwind_boundary boolean not null default false, -- If true, backward unwind walk stops here (does not include this node).
  unwind_on_failure boolean not null default true, -- If true, terminal failure of this node triggers automatic pipeline unwind.

  state text not null default 'pending',
  -- pending: waiting for predecessors
  -- executable: all predecessors done, ready to be claimed
  -- in_progress: claimed by the tick loop, work happening
  -- finished: work completed successfully
  -- failed: work failed
  -- cancelled: will never run, pipeline abandoned. Treated as done for FIFO/promotion.
  -- unwound: unwind completed successfully (terminal)
  -- unwind_failed: unwind handler failed, terminal, requires operator intervention

  started_at timestamp with time zone,
  finished_at timestamp with time zone,

  created_at timestamp with time zone not null default now(),
  updated_at timestamp with time zone not null default now(),

  unique (pipeline_id, event),

  foreign key (pipeline_id) references pipeline_engine_pipeline(pipeline_id)
);

create table pipeline_engine_edge (
  edge_id text primary key default ('edge-' || random_string(12)),

  from_node_id text not null, -- Predecessor node. Must finish before to_node_id can run.
  to_node_id text not null, -- Successor node.

  created_at timestamp with time zone not null default now(),

  unique (from_node_id, to_node_id),

  foreign key (from_node_id) references pipeline_engine_node(node_id),
  foreign key (to_node_id) references pipeline_engine_node(node_id)
);

create table pipeline_engine_job (
  job_id text primary key default ('job-' || random_string(12)),

  node_id text not null, -- The node this job is executing.

  state text not null default 'running', -- running | succeeded | failed
  error text, -- Error message if failed.
  last_heartbeat_at timestamp with time zone not null default now(),

  created_at timestamp with time zone not null default now(),
  updated_at timestamp with time zone not null default now(),
  finished_at timestamp with time zone,

  foreign key (node_id) references pipeline_engine_node(node_id)
);

create table pipeline_engine_node_event (
  event_id text primary key default ('nevt-' || random_string(12)),

  node_id text not null,
  to_state text not null,
  reason text not null, -- seal, promote, claim, succeed, fail, cancel, retry, release_stale, unwind

  event_seq serial not null,
  created_at timestamp with time zone not null default now(),

  foreign key (node_id) references pipeline_engine_node(node_id)
);

create index idx_node_event_node_id on pipeline_engine_node_event (node_id, event_seq);

create table pipeline_engine_pipeline_event (
  event_id text primary key default ('pevt-' || random_string(12)),

  pipeline_id text not null,
  to_state text not null,
  reason text not null, -- finish, cancel, unwind

  created_at timestamp with time zone not null default now(),

  foreign key (pipeline_id) references pipeline_engine_pipeline(pipeline_id)
);

create index idx_pipeline_event_pipeline_id on pipeline_engine_pipeline_event (pipeline_id, created_at);

insert into migration (migration_label) values
  ('bootstrap-schema')
;

COMMIT;
