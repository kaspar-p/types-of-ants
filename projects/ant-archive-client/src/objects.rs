/// The biggest object ant-archive takes, in bytes. ant-data-farm's hourly backup outgrew a
/// gibibyte, and ant-backing-it-up alerts on its backups nearing this.
pub const MAX_OBJECT_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// A node ID or hostname to put every shard of an upload on, for a client with the
/// `can_select_storage_node` capability.
pub const SELECT_STORAGE_NODE_HEADER: &str = "x-ant-capability-can-select-storage-node";
