# ant-worker-process-exporter

A wrapper for [process-exporter](https://github.com/ncabatoff/process-exporter),
each host's memory, CPU, disk I/O and page faults per program, which
[ant-worker-node-metrics-exporter](../ant-worker-node-metrics-exporter) only has
for the whole host.

There's a typesofants wrapper for the project because the deployment mechanism
is unique.
