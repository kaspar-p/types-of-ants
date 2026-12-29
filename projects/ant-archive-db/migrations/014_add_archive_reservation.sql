BEGIN;

-- Room an upload holds on a storage node for all of its object's shards, from when it's placed
-- until it completes, so uploads placed at the same time, by any ant-archive instance, don't fill
-- a node past its capacity. A node's used bytes are its placements' and, of each reservation, the
-- bytes its object hasn't placed there yet. An upload that never completes holds its room until
-- the vacuum purges its object.
create table archive_reservation (
    object_id text not null,
    storage_node_id text not null,

    -- What the object puts on the node: one shard of every chunk.
    reserved_bytes bigint not null,

    created_at timestamp with time zone not null default now(),

    primary key (object_id, storage_node_id),
    foreign key (object_id) references archive_object(object_id),
    foreign key (storage_node_id) references archive_storage_node(storage_node_id)
);

insert into migration (migration_label) values ('add-archive-reservation');

COMMIT;
