# ant-worker-ebpf-exporter

A wrapper for [ebpf_exporter](https://github.com/cloudflare/ebpf_exporter),
each host's kernel metrics that only eBPF can count, from programs in this
project: each is `<name>.bpf.c`, compiled to `<name>.bpf.o`, with `<name>.yaml`
saying how its maps become metrics, named `ebpf_exporter_*`.

- `slab`: allocations from the slab cache `/proc/slabinfo` calls `vmap_area`,
  and frees of them, by the kernel stack that allocated each object. SLUB merges
  caches of one object size into one named after the first, so the stacks tell
  apart what that line counts. What a stack still holds is
  `ebpf_exporter_slab_vmap_area_allocations_total - ebpf_exporter_slab_vmap_area_frees_total`.

Building compiles the programs with a clang that has a BPF target, like
Homebrew's LLVM (`brew install llvm`): Apple's clang has none.

There's a typesofants wrapper for the project because the deployment mechanism
is unique.
